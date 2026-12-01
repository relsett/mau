import CryptoKit
import XCTest
@testable import Mau

final class HostsTests: XCTestCase {
    private let host = "0123456789abcdef"

    func testThePrimarysIdsStayAsTheyAre() {
        for id in ["tmux:%12", "herdr:w1:p3", "tmux:%3#reviewer", "~notahost~x", "~0123~x"] {
            XCTAssertEqual(HostID.qualify(id, host: nil), id)
            XCTAssertNil(HostID.split(id).host, id)
            XCTAssertEqual(HostID.split(id).id, id)
        }
    }

    func testAnotherComputersIdsGoThereAndBack() {
        for id in ["tmux:%12", "herdr:w1:p3", "tmux:%3#reviewer", "a~b"] {
            let q = HostID.qualify(id, host: host)
            XCTAssertEqual(q, "~\(host)~\(id)")
            XCTAssertEqual(HostID.split(q).host, host)
            XCTAssertEqual(HostID.split(q).id, id)
        }
        // A subagent of such a session is that session's id with "#agent": still its computer's.
        let sub = HostID.qualify("tmux:%3", host: host) + "#reviewer"
        XCTAssertEqual(HostID.split(sub).host, host)
        XCTAssertEqual(HostID.split(sub).id, "tmux:%3#reviewer")
    }

    func testAComputerGoesByItsFirst16HexDigits() {
        XCTAssertEqual(HostID.short(String(repeating: "AB", count: 32)), "abababababababab")
    }

    func testAQualifiedIdLeavesALiveActivityLinkIntact() throws {
        let id = HostID.qualify("herdr:w1:p3", host: host)
        let url = try XCTUnwrap(LiveLink.url(session: id))
        XCTAssertEqual(LiveLink.session(in: url), id)
    }

    /// Forgetting the Mac takes the phone's identity towards it and the push key it seals with:
    /// a Mac that never heard the phone leave can neither let it back in on the old identity nor
    /// send it anything that opens.
    @MainActor
    func testForgettingTheMacTakesItsIdentityAndPushKey() throws {
        let account = "phone-key.unit-\(UUID().uuidString.prefix(8))"
        defer { Keychain.write("", for: account) }
        let identity = try Connection.phoneKey(account)
        XCTAssertEqual(try Connection.phoneKey(account), identity, "the identity changes while paired")
        let ticket = "mau1:" + String(repeating: "e", count: 64) + "-" + String(repeating: "f", count: 32)
        guard let push = PushKey.hex(for: ticket), let key = Data(hex: push) else { throw XCTSkip("no shared keychain group here") }
        let sealed = try XCTUnwrap(AES.GCM.seal(Data("hi".utf8), using: SymmetricKey(data: key)).combined).base64EncodedString()
        XCTAssertEqual(PushKey.open(sealed), Data("hi".utf8))

        // Forget drops the kept pairing of the app hosting the tests: put back after.
        let kept = UserDefaults.standard.string(forKey: "ticket")
        defer { UserDefaults.standard.set(kept, forKey: "ticket") }
        let model = AppModel(connection: Connection(askForPush: false, keyAccount: account), list: SessionList(), backend: FakeBackend())
        model.forget()

        XCTAssertNil(try Keychain.read(account), "the identity outlives Forget")
        XCTAssertNotEqual(try Connection.phoneKey(account), identity, "the next pairing reuses the old identity")
        XCTAssertNil(PushKey.open(sealed), "what the forgotten Mac seals still opens")
        XCTAssertNotEqual(PushKey.hex(for: ticket), push, "the same Mac paired again gets the old push key")
        PushKey.forgetPrimary()
    }

    /// Another Mac is paired as the primary under an identity of its own: the old one stays for
    /// the Mac to go back to until the new one lets the phone in, then gives way to it.
    @MainActor
    func testSwitchingMacsTakesANewIdentity() throws {
        let account = "phone-key.unit-\(UUID().uuidString.prefix(8))"
        let c = Connection(askForPush: false, keyAccount: account)
        defer { c.forgetIdentity() }
        let old = try Connection.phoneKey(account)

        // Turned away: back to the old identity, the new one gone.
        c.useNextIdentity()
        XCTAssertEqual(c.keyAccount, c.nextAccount)
        let refused = try Connection.phoneKey(c.keyAccount)
        XCTAssertNotEqual(refused, old, "the new Mac gets the old identity")
        c.dropNextIdentity()
        XCTAssertEqual(c.keyAccount, account)
        XCTAssertEqual(try Connection.phoneKey(account), old, "the Mac to go back to no longer knows the phone")
        XCTAssertNil(try Keychain.read(c.nextAccount))

        // Let in: the new identity is the one from now on, kept where the next launch reads it.
        c.useNextIdentity()
        let next = try Connection.phoneKey(c.keyAccount)
        XCTAssertNotEqual(next, refused, "a second try reuses the identity a refusing Mac saw")
        XCTAssertTrue(c.adoptNextIdentity())
        XCTAssertEqual(c.keyAccount, account)
        XCTAssertEqual(try Connection.phoneKey(account), next)
        XCTAssertNil(try Keychain.read(c.nextAccount))

        // Forget takes both.
        c.useNextIdentity()
        _ = try Connection.phoneKey(c.keyAccount)
        c.forgetIdentity()
        XCTAssertEqual(c.keyAccount, account)
        XCTAssertNil(try Keychain.read(account))
        XCTAssertNil(try Keychain.read(c.nextAccount))
    }

    /// Adding a host whose identity an earlier install of the app left in the keychain (deleted
    /// without forgetting it first) starts a new one; one this install made or used stays.
    @MainActor
    func testAStaleIdentityTowardsAHostGoes() throws {
        let mac = UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased() + String(repeating: "0", count: 32)
        let ticket = "mau1:" + mac + "-" + String(repeating: "f", count: 32)
        let account = ExtraHost.account(HostID.short(mac))
        let ownBefore = UserDefaults.standard.stringArray(forKey: Connection.ownKey)
        defer {
            Keychain.write("", for: account)
            UserDefaults.standard.set(ownBefore, forKey: Connection.ownKey)
        }
        XCTAssertFalse(ExtraHost.dropStale(ticket: ticket), "nothing to drop")
        _ = try Connection.phoneKey(account)
        XCTAssertTrue(ExtraHost.dropStale(ticket: ticket))
        XCTAssertNil(try Keychain.read(account), "the identity of an earlier install stays")

        let ours = try Connection.phoneKey(account)
        Connection.markOwn(account)
        XCTAssertTrue(Connection.isOwn(account))
        XCTAssertFalse(ExtraHost.dropStale(ticket: ticket))
        XCTAssertEqual(try Connection.phoneKey(account), ours, "this install's identity went")
    }

    @MainActor
    func testAnotherComputersSessionsAreListedUnderItsName() {
        let ticket = "mau1:" + String(repeating: "c", count: 64) + "-" + String(repeating: "d", count: 32)
        let h = ExtraHost(ticket: ticket, name: "my-server")
        defer { h.storage.wipe() }
        h.didList([
            SessionInfo(id: "tmux:%1", backend: "tmux", agent: "claude", title: "t", cwd: "/home/a/work/shop", status: .idle,
                        activityMs: 0, hasChat: true, lastMessageMs: 0, lastReplyMs: 0, seenMs: 0, group: "", space: nil, spaceOrder: 0),
            SessionInfo(id: "herdr:w1:p1", backend: "herdr", agent: "codex", title: "u", cwd: "/home/a", status: .idle,
                        activityMs: 0, hasChat: true, lastMessageMs: 0, lastReplyMs: 0, seenMs: 0, group: "infra", space: "w1", spaceOrder: 1),
        ])
        XCTAssertEqual(h.host, String(repeating: "c", count: 16))
        XCTAssertEqual(h.listed.map(\.id), ["~cccccccccccccccc~tmux:%1", "~cccccccccccccccc~herdr:w1:p1"])
        XCTAssertEqual(h.listed.map(\.group), ["my-server · shop", "my-server · infra"])
        // Kept for the next launch, in its own ids.
        XCTAssertEqual(ExtraHost(ticket: ticket, name: "x").sessions.map(\.id), ["tmux:%1", "herdr:w1:p1"])
    }

    /// What you have seen of another computer's sessions is kept with that computer, so
    /// forgetting the Mac leaves it, and forgetting the computer takes it along.
    @MainActor
    func testSeenStateLivesWithItsComputer() {
        let defaults = UserDefaults(suiteName: "hosts-test-\(UUID().uuidString)")!
        let caches = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let mac = MacStorage(mac: "1111111111111111", defaults: defaults, caches: caches)
        let server = MacStorage(mac: host, defaults: defaults, caches: caches)
        let list = SessionList()
        list.extraStorages = { [server] }
        list.use(mac)
        let far = HostID.qualify("tmux:%1", host: host)
        func info(_ id: String) -> SessionInfo {
            SessionInfo(id: id, backend: "tmux", agent: "claude", title: "t", cwd: "/a", status: .idle, activityMs: 1,
                        hasChat: true, lastMessageMs: 1, lastReplyMs: 5, seenMs: 0, group: "", space: nil, spaceOrder: 0)
        }
        list.didList([info("tmux:%1"), info(far)], visible: nil)
        XCTAssertEqual(mac.seen.keys.sorted(), ["tmux:%1"])
        XCTAssertEqual(server.seen.keys.sorted(), [far])
        // Its sessions' stores keep their drafts with it too.
        list.store(far).storage?.setDraft("hi", for: far)
        XCTAssertEqual(server.draft(far), "hi")
        XCTAssertNil(mac.draft(far))
        mac.wipe()
        XCTAssertEqual(server.draft(far), "hi")
    }
}
