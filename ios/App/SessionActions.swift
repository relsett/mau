import SwiftUI

// What you do to a session from the list or its settings (rename, close, show on the Mac):
// offered only while the Mac answers, and said when it did not happen.

extension AppModel {
    /// The Mac answers now: what is asked of it can be done.
    var reachesMac: Bool {
        if case .online = conn { return !macLost }
        return false
    }
}

/// Something asked of the Mac that did not happen, to say so.
struct Failure: Identifiable {
    let id = UUID()
    let title: LocalizedStringKey
    let message: String

    init(_ title: LocalizedStringKey, _ error: Error) {
        self.title = title
        message = error.userMessage
    }
}

extension View {
    /// Says what did not happen and why.
    /// On a view of its own: two alerts on one view break the first one's buttons (the rename
    /// alert's Save did nothing).
    func failureAlert(_ failure: Binding<Failure?>) -> some View {
        background {
            Color.clear.alert(Text(failure.wrappedValue?.title ?? ""),
                              isPresented: Binding(get: { failure.wrappedValue != nil }, set: { if !$0 { failure.wrappedValue = nil } }),
                              presenting: failure.wrappedValue) { _ in
                Button("OK", role: .cancel) {}
            } message: { f in
                Text(verbatim: f.message)
            }
        }
    }
}

/// A session being renamed, with the name it has now.
struct SessionToRename: Equatable {
    let id: String
    let title: String
}
