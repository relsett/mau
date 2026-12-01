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

    /// Codex sets the effort through `/model`, keeping the model; the others by `/effort`.
    func testEffortCommand() {
        XCTAssertEqual(SessionSettings.effortCommand("codex", "high"), "/model --reasoning=high")
        XCTAssertEqual(SessionSettings.effortCommand("omp", "low"), "/effort low")
        XCTAssertEqual(SessionSettings.effortCommand("claude", "max"), "/effort max")
    }
}
