import Foundation
import XCTest
@testable import Mau

@MainActor
final class TelemetryTests: XCTestCase {
    private actor Recorder {
        var requests: [URLRequest] = []
        var statuses: [Int] = []
        func record(_ request: URLRequest) -> Int {
            requests.append(request)
            return statuses.isEmpty ? 200 : statuses.removeFirst()
        }
        func respond(with statuses: [Int]) { self.statuses = statuses }
    }

    private var suite = ""
    private var defaults: UserDefaults!

    override func setUp() async throws {
        suite = "MauTests.telemetry.\(UUID().uuidString)"
        defaults = UserDefaults(suiteName: suite)
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suite)
    }

    private func make(_ recorder: Recorder) -> Telemetry {
        Telemetry(defaults: defaults) { request in await recorder.record(request) }
    }

    private func settle() async {
        for _ in 0..<20 { await Task.yield() }
    }

    func testEndpointFollowsTheAppKeyRegion() {
        XCTAssertEqual(Telemetry.endpoint(appKey: "A-EU-1234567890", host: nil)?.absoluteString,
                       "https://eu.aptabase.com/api/v0/events")
        XCTAssertEqual(Telemetry.endpoint(appKey: "A-US-1234567890", host: nil)?.absoluteString,
                       "https://us.aptabase.com/api/v0/events")
        XCTAssertEqual(Telemetry.endpoint(appKey: "A-SH-1234567890", host: "https://stats.example.com/")?.absoluteString,
                       "https://stats.example.com/api/v0/events")
        XCTAssertNil(Telemetry.endpoint(appKey: "A-SH-1234567890", host: nil))
        XCTAssertNil(Telemetry.endpoint(appKey: "", host: nil))
        XCTAssertNil(Telemetry.endpoint(appKey: "not-a-key", host: nil))
    }

    func testNothingIsQueuedWithoutAKeyOrWhenTurnedOff() async {
        let recorder = Recorder()
        let telemetry = make(recorder)
        telemetry.track(.macForgotten)
        XCTAssertTrue(telemetry.queue.isEmpty)

        telemetry.configure(appKey: "A-EU-1234567890", host: nil)
        defaults.set(false, forKey: Telemetry.enabledKey)
        telemetry.track(.macForgotten)
        telemetry.flush()
        await settle()
        XCTAssertTrue(telemetry.queue.isEmpty)
        let sent = await recorder.requests
        XCTAssertTrue(sent.isEmpty)
    }

    func testBatchIsPostedInAptabaseFormat() async throws {
        let recorder = Recorder()
        let telemetry = make(recorder)
        telemetry.configure(appKey: "A-EU-1234567890", host: nil)
        telemetry.track(.dictationCompleted(engine: .local, seconds: Telemetry.SpeechLength(seconds: 2.5), from: .watch))
        telemetry.flush()
        await settle()

        let requests = await recorder.requests
        let request = try XCTUnwrap(requests.first)
        XCTAssertEqual(request.httpMethod, "POST")
        XCTAssertEqual(request.value(forHTTPHeaderField: "App-Key"), "A-EU-1234567890")
        let body = try XCTUnwrap(request.httpBody)
        let events = try XCTUnwrap(JSONSerialization.jsonObject(with: body) as? [[String: Any]])
        XCTAssertEqual(events.count, 1)
        let event = events[0]
        XCTAssertEqual(event["eventName"] as? String, "dictation_completed")
        XCTAssertNotNil(event["sessionId"] as? String)
        let timestamp = try XCTUnwrap(event["timestamp"] as? String)
        XCTAssertNotNil(timestamp.range(of: #"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$"#, options: .regularExpression))
        let props = try XCTUnwrap(event["props"] as? [String: Any])
        XCTAssertEqual(props as? [String: String], ["engine": "local", "seconds": "<5", "from": "watch"])
        let system = try XCTUnwrap(event["systemProps"] as? [String: Any])
        XCTAssertEqual(system["osName"] as? String, "iOS")
        XCTAssertTrue(telemetry.queue.isEmpty)
    }

    func testServerErrorKeepsTheBatchAndRejectionDropsIt() async {
        let recorder = Recorder()
        await recorder.respond(with: [503, 400])
        let telemetry = make(recorder)
        telemetry.configure(appKey: "A-EU-1234567890", host: nil)
        telemetry.track(.macForgotten)

        telemetry.flush()
        await settle()
        XCTAssertEqual(telemetry.queue.map(\.eventName), ["mac_forgotten"], "A 5xx response is retried later")

        telemetry.flush()
        await settle()
        XCTAssertTrue(telemetry.queue.isEmpty, "A 4xx response is not retried")
        let count = await recorder.requests.count
        XCTAssertEqual(count, 2)
    }

    func testFailureReasonsAreCoarse() {
        XCTAssertEqual(Telemetry.Reason(MauError.Unreachable), .unreachable)
        XCTAssertEqual(Telemetry.Reason(MauError.Rejected(message: "the session /Users/me/secret is gone")), .rejected)
        XCTAssertEqual(Telemetry.Reason(URLError(.notConnectedToInternet)), .network)
        XCTAssertEqual(Telemetry.Reason(VoiceError.message("Anything the user said")), .voice)
        XCTAssertEqual(Telemetry.Agent("claude"), .claude)
        XCTAssertEqual(Telemetry.Agent("codex-app"), .codex)
        XCTAssertEqual(Telemetry.Agent("my-private-agent"), .other)
        XCTAssertEqual(Telemetry.Mode("plan"), .plan)
        XCTAssertEqual(Telemetry.Mode("something-new"), .other)
        XCTAssertEqual([0, 1, 2, 5].map { Telemetry.Count($0).rawValue }, ["0", "1", "2+", "2+"])
        XCTAssertEqual([1.0, 5, 14.9, 15, 60].map { Telemetry.SpeechLength(seconds: $0).rawValue }, ["<5", "5-15", "5-15", "15-60", "60+"])
    }

    /// UI tests and scripts/phone-test launch the app with MAU_… variables: nothing is sent then.
    func testTestLaunchesSendNothing() {
        let telemetry = make(Recorder())
        telemetry.start(environment: ["MAU_TICKET": "mau1:…"])
        XCTAssertNil(telemetry.endpoint)
        telemetry.start(environment: ["XCTestConfigurationFilePath": "/tmp/x.xctestconfiguration"])
        XCTAssertNil(telemetry.endpoint)
        telemetry.start(environment: ["MAU_TRACE": "1"])
        XCTAssertNotNil(telemetry.endpoint)
    }

    func testTurningItOffDropsWhatIsQueued() {
        let telemetry = make(Recorder())
        telemetry.configure(appKey: Telemetry.appKey, host: nil)
        telemetry.track(.macForgotten)
        XCTAssertEqual(telemetry.queue.count, 1)
        telemetry.isEnabled = false
        XCTAssertTrue(telemetry.queue.isEmpty)
    }
}

@MainActor
final class TelemetryActiveDayTests: XCTestCase {
    func testActiveDayIsSentOncePerDayWithInstallAge() {
        let suite = "MauTests.activeDay.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        let telemetry = Telemetry(defaults: defaults) { _ in 200 }
        telemetry.configure(appKey: "A-EU-1234567890", host: nil)
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC")!
        let day0 = Date(timeIntervalSince1970: 1_790_000_000)

        telemetry.trackActiveDay(now: day0, calendar: calendar)
        telemetry.trackActiveDay(now: day0.addingTimeInterval(3_600), calendar: calendar)
        telemetry.trackActiveDay(now: day0.addingTimeInterval(86_400 * 3), calendar: calendar)
        telemetry.trackActiveDay(now: day0.addingTimeInterval(86_400 * 40), calendar: calendar)

        let sent = telemetry.queue.filter { $0.eventName == "active_day" }
        XCTAssertEqual(sent.map { $0.props["install_age"] }, [.string("0"), .string("2-7"), .string("30+")])
    }

    func testAgeBuckets() {
        XCTAssertEqual([0, 1, 2, 7, 8, 30, 31].map { Telemetry.InstallAge(days: $0).rawValue }, ["0", "1", "2-7", "2-7", "8-30", "8-30", "30+"])
    }

    /// Every event's properties are words from closed lists or flags: what each case sends.
    func testEventsSendOnlyEnumeratedWords() {
        let failed = Telemetry.Event.dictationFailed(engine: .openRouter, seconds: nil, from: .watch, reason: .error(.network))
        XCTAssertEqual(failed.name, "dictation_failed")
        XCTAssertEqual(failed.props, ["engine": .string("openRouter"), "from": .string("watch"), "reason": .string("network")])
        XCTAssertEqual(Telemetry.Event.dictationCompleted(engine: .computer, seconds: .under5, from: .app).props["engine"], .string("computer"))
        let sent = Telemetry.Event.messageSent(input: .voice, from: .watch, images: .many, agent: .other)
        XCTAssertEqual(sent.props, ["input": .string("voice"), "from": .string("watch"), "images": .string("2+"), "agent": .string("other")])
        XCTAssertEqual(Telemetry.Event.questionAnswered(.choice, from: .notification).props, ["kind": .string("choice"), "from": .string("notification")])
        XCTAssertEqual(Telemetry.Event.localModelDownload(.failed(.timeout)).props, ["result": .string("failed"), "reason": .string("timeout")])
    }
}
