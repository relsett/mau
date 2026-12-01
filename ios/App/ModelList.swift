import SwiftUI

/// The agent's models; long lists (Oh My Pi's catalog) can be searched.
struct ModelList: View {
    let models: [AgentModel]
    @Binding var selection: String
    /// A "Default" row first: the agent's own choice (New Session).
    var withDefault = true
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""

    var body: some View {
        List {
            if withDefault && query.isEmpty { row(id: "", name: String(localized: "Default")) }
            ForEach(shown, id: \.id) { m in row(id: m.id, name: m.name) }
        }
        .navigationTitle("Model")
        .navigationBarTitleDisplayMode(.inline)
        .modifier(Searchable(on: models.count > 12, query: $query))
    }

    private var shown: [AgentModel] {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        return q.isEmpty ? models : models.filter { $0.name.lowercased().contains(q) || $0.id.lowercased().contains(q) }
    }

    private func row(id: String, name: String) -> some View {
        Button {
            selection = id
            dismiss()
        } label: {
            HStack {
                Text(verbatim: name).foregroundStyle(.primary)
                Spacer()
                if selection == id {
                    Image(systemName: "checkmark").font(.body.weight(.semibold)).foregroundStyle(.tint)
                }
            }
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("model-row")
        .accessibilityAddTraits(selection == id ? .isSelected : [])
    }
}

struct Searchable: ViewModifier {
    let on: Bool
    @Binding var query: String

    func body(content: Content) -> some View {
        if on { content.searchable(text: $query) } else { content }
    }
}
