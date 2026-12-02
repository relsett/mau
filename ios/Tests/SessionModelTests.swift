import XCTest
@testable import Mau

/// The model a Codex or Oh My Pi session runs, found in what its computer offers.
@MainActor
final class SessionModelTests: XCTestCase {
    private func m(_ agent: String, _ id: String) -> AgentModel { AgentModel(agent: agent, id: id, name: id) }

    func testCodexByItsSlug() {
        let codex = [m("codex", "gpt-6-sol"), m("codex", "gpt-6-astra")]
        XCTAssertEqual(SessionSettings.running("gpt-6-astra", in: codex), "gpt-6-astra")
        XCTAssertNil(SessionSettings.running("gpt-5", in: codex))
        XCTAssertNil(SessionSettings.running(nil, in: codex))
    }

    func testOmpByTheLastPartOfItsSelector() {
        let omp = [m("omp", "kimi-code/k3"), m("omp", "openrouter/deepseek/deepseek-v4.1-flash")]
        XCTAssertEqual(SessionSettings.running("deepseek-v4.1-flash", in: omp), "openrouter/deepseek/deepseek-v4.1-flash")
        XCTAssertEqual(SessionSettings.running("k3", in: omp), "kimi-code/k3")
    }

    /// The host names Claude's models in Claude's words, through whatever provider.
    func testOmpClaudeModelInClaudesWords() {
        let omp = [m("omp", "openrouter/~anthropic/claude-fable-latest"), m("omp", "anthropic/claude-opus-5-5")]
        XCTAssertEqual(SessionSettings.running("Opus 5.5", in: omp), "anthropic/claude-opus-5-5")
        XCTAssertEqual(SessionSettings.running("Fable", in: omp), "openrouter/~anthropic/claude-fable-latest")
    }

    func testPrettyAsTheHostSaysIt() {
        XCTAssertEqual(SessionSettings.pretty("claude-opus-5-5"), "Opus 5.5")
        XCTAssertEqual(SessionSettings.pretty("claude-sonnet-4-5-20250929"), "Sonnet 4.5")
        XCTAssertEqual(SessionSettings.pretty("gpt-6-astra"), "gpt-6-astra")
    }

    /// Only a name is typed into the agent's composer.
    func testOnlyPlainNames() {
        XCTAssertTrue(SessionSettings.plain("openrouter/~anthropic/claude-fable-latest"))
        XCTAssertTrue(SessionSettings.plain("gpt-6.2-sol"))
        XCTAssertFalse(SessionSettings.plain("--yolo"))
        XCTAssertFalse(SessionSettings.plain("a b"))
        XCTAssertFalse(SessionSettings.plain("a\nb"))
        XCTAssertFalse(SessionSettings.plain(""))
    }

    /// Claude Code shows its model as "Opus 5.5", and takes it as "opus".
    func testClaudeByItsFamily() {
        let claude = [m("claude", "fable"), m("claude", "opus")]
        XCTAssertEqual(SessionSettings.running("Opus 5.5", in: claude), "opus")
        XCTAssertEqual(SessionSettings.running("Fable", in: claude), "fable")
        XCTAssertNil(SessionSettings.running("Opusculum", in: claude))
    }

    /// A few short names are segments, Codex's long ones a list.
    func testSegmentsOnlyWhenTheyFit() {
        XCTAssertTrue(SessionSettings.segmented(["fable", "opus", "sonnet", "haiku"].map { AgentModel(agent: "claude", id: $0, name: $0.capitalized) }))
        XCTAssertFalse(SessionSettings.segmented([AgentModel(agent: "codex", id: "gpt-6-sol", name: "GPT-6-Sol")]))
        XCTAssertFalse(SessionSettings.segmented((1...5).map { m("claude", "m\($0)") }))
        XCTAssertFalse(SessionSettings.segmented([]))
    }

    /// The computer's command, the effort's or the model's id in its "{}".
    func testCommandsFilledIn() {
        XCTAssertEqual(AgentSpec.fill("/model --reasoning={}", "high"), "/model --reasoning=high")
        XCTAssertEqual(AgentSpec.fill("/switch {}", "kimi-code/k3"), "/switch kimi-code/k3")
    }
}

/// What the computers say about their agents and holders, and in which words it is shown.
@MainActor
final class CatalogTests: XCTestCase {
    private var defaults: UserDefaults {
        let d = UserDefaults(suiteName: "CatalogTests")!
        return d
    }

    override func setUp() async throws {
        UserDefaults(suiteName: "CatalogTests")!.removePersistentDomain(forName: "CatalogTests")
    }

    private func caps(_ agents: [String], holders: [String], words: [String: [String: String]]) -> Capabilities {
        Capabilities(agents: agents.map { AgentSpec(id: $0, name: "agent.\($0)", starts: true, chat: true, models: [], switchModel: nil,
                                                    idleOnly: false, efforts: [], effortCommand: nil, modes: [], compact: nil,
                                                    sendNow: $0 == "claude", shell: false, commands: []) },
                     holders: holders.map { Named(id: $0, name: "holder.\($0)") }, words: words)
    }

    func testWordsInTheFirstLanguageTheComputerHas() {
        let c = Catalog(defaults: defaults)
        c.set(caps(["claude"], holders: [], words: ["en": ["agent.claude": "Claude", "x": "Ask"], "ru": ["x": "Спрашивать"]]), host: nil)
        let ru = Catalog.languages.first == "ru"
        XCTAssertEqual(c.word("x"), ru ? "Спрашивать" : "Ask")
        XCTAssertEqual(c.word("agent.claude"), "Claude", "only in English: English")
        XCTAssertEqual(c.word("nowhere"), "nowhere", "no words: the key")
        XCTAssertEqual(c.agentName("claude"), "Claude")
        XCTAssertEqual(c.agentName("gemini"), "gemini", "an agent no computer knows: its id")
    }

    func testEachComputerItsOwnAgentsAndAllTheirHolders() {
        let c = Catalog(defaults: defaults)
        c.set(caps(["claude"], holders: ["herdr", "tmux"], words: [:]), host: nil)
        c.set(caps(["codex"], holders: ["zellij", "tmux"], words: [:]), host: "0123456789abcdef")
        XCTAssertEqual(c.starting(on: nil).map(\.id), ["claude"])
        XCTAssertEqual(c.starting(on: "0123456789abcdef").map(\.id), ["codex"])
        XCTAssertEqual(c.agent("claude", on: nil)?.sendNow, true)
        XCTAssertNotNil(c.agent("claude", on: "0123456789abcdef"), "known on another computer")
        XCTAssertEqual(c.holderOrder, ["herdr", "tmux", "zellij"])
        c.forget(host: "0123456789abcdef")
        XCTAssertEqual(c.holderOrder, ["herdr", "tmux"])
    }

    func testKeptForTheNextLaunch() {
        Catalog(defaults: defaults).set(caps(["omp"], holders: ["tmux"], words: ["en": ["agent.omp": "Oh My Pi"]]), host: nil)
        let next = Catalog(defaults: defaults)
        XCTAssertEqual(next.agentName("omp"), "Oh My Pi")
        XCTAssertEqual(next.holderOrder, ["tmux"])
    }
}
