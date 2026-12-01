import SwiftUI

// Liquid Glass is the control layer only: what floats over the chat and the list (the
// composer, the cards above it, the floating buttons). Content stays on solid surfaces.
// Before iOS 26 the same places get a material.

extension View {
    /// A floating control surface in the given shape.
    @ViewBuilder func glass<S: Shape>(in shape: S, tint: Color? = nil, interactive: Bool = false) -> some View {
        if #available(iOS 26, *) {
            glassEffect(Self.glassStyle(tint, interactive), in: shape)
        } else if let tint {
            background(tint, in: shape)
        } else {
            background(.regularMaterial, in: shape)
        }
    }

    /// A card of the control layer: a question, the plan, what runs.
    func glassCard() -> some View {
        glass(in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
    }

    @available(iOS 26, *)
    private static func glassStyle(_ tint: Color?, _ interactive: Bool) -> Glass {
        var g = Glass.regular
        if let tint { g = g.tint(tint) }
        if interactive { g = g.interactive() }
        return g
    }

    /// Text that scrolls under the title or the controls fades out solidly instead of showing
    /// through them (the default soft edge left a blue bubble behind the session's model line).
    @ViewBuilder func solidEdges(_ edges: Edge.Set = [.top, .bottom]) -> some View {
        if #available(iOS 26, *) {
            scrollEdgeEffectStyle(.hard, for: edges)
        } else {
            self
        }
    }

    /// Controls pinned to the bottom edge: the chat scrolls on under them.
    @ViewBuilder func bottomControls<C: View>(@ViewBuilder _ content: () -> C) -> some View {
        if #available(iOS 26, *) {
            safeAreaBar(edge: .bottom, spacing: 0, content: content)
        } else {
            safeAreaInset(edge: .bottom, spacing: 0) { content().background(.bar) }
        }
    }

    /// The system's glass buttons: prominent in the accent for the one main action.
    @ViewBuilder func glassButton(prominent: Bool = false) -> some View {
        if #available(iOS 26, *) {
            // Prominent: white words on the fill, deeper than the accent in the dark.
            if prominent { buttonStyle(.glassProminent).tint(Palette.fill) } else { buttonStyle(.glass) }
        } else {
            if prominent { buttonStyle(.borderedProminent).tint(Palette.fill) } else { buttonStyle(.bordered) }
        }
    }
}

/// Glass shapes near each other blend and morph as they come and go.
struct GlassGroup<Content: View>: View {
    var spacing: CGFloat = 10
    @ViewBuilder var content: Content

    var body: some View {
        if #available(iOS 26, *) {
            GlassEffectContainer(spacing: spacing) { content }
        } else {
            content
        }
    }
}

extension View {
    /// Back only from the screen's left edge. Since iOS 26 a swipe to the right anywhere on the
    /// screen goes back; on a chat, a scroll that is not quite vertical then drags the whole
    /// screen sideways.
    func backSwipeFromEdgeOnly() -> some View {
        background(EdgeOnlyBack().frame(width: 0, height: 0))
    }
}

private struct EdgeOnlyBack: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> Controller { Controller() }
    func updateUIViewController(_ controller: Controller, context: Context) {}

    final class Controller: UIViewController {
        override func viewWillAppear(_ animated: Bool) {
            super.viewWillAppear(animated)
            edgeOnly(true)
        }

        /// Not yet in the navigation controller when it was about to appear: now it is.
        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            edgeOnly(true)
        }

        override func viewWillDisappear(_ animated: Bool) {
            super.viewWillDisappear(animated)
            edgeOnly(false)
        }

        private func edgeOnly(_ on: Bool) {
            if #available(iOS 26, *) { navigationController?.interactiveContentPopGestureRecognizer?.isEnabled = !on }
        }
    }
}
