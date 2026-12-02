import Foundation

/// The agents' names in the app's words, for the Live Activity, which cannot ask the computer:
/// the app keeps them in the app group whenever a computer tells it (`Catalog`).
enum AgentNames {
    private static let key = "agentNames"
    private static var shared: UserDefaults? { UserDefaults(suiteName: "group.com.relsett.mau") }

    /// Its name, else its id as it is.
    static func name(_ agent: String) -> String {
        (shared?.dictionary(forKey: key) as? [String: String])?[agent] ?? agent
    }

    static func keep(_ names: [String: String]) {
        guard let shared, (shared.dictionary(forKey: key) as? [String: String]) != names else { return }
        shared.set(names, forKey: key)
    }
}
