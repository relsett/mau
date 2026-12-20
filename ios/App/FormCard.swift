import SwiftUI

/// Claude's question form (AskUserQuestion), one question at a time like on the Mac: a tap
/// picks an option and moves on; several picks where allowed; your own words instead.
struct FormCard: View {
    @Environment(AppModel.self) private var model
    let store: SessionStore
    let form: QuestionForm
    var cap: CGFloat = 380

    @State private var page = 0
    @State private var picks: [[UInt32]] = []
    @State private var texts: [String] = []
    /// The answers did not reach the Mac: why, above the button that sends them again.
    @State private var failed: String?
    @State private var contentHeight: CGFloat = 0
    @FocusState private var typing: Bool

    private var count: Int { form.questions.count }

    var body: some View {
        let q = form.questions[min(page, count - 1)]
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                if !q.header.isEmpty {
                    Text(verbatim: q.header.uppercased())
                        .font(.caption.weight(.semibold))
                        .tracking(0.6)
                        .foregroundStyle(.secondary)
                }
                Spacer()
                if count > 1 {
                    HStack(spacing: 5) {
                        ForEach(0..<count, id: \.self) { i in
                            Capsule()
                                .fill(Color.primary.opacity(i == page ? 0.6 : answered(i) ? 0.3 : 0.12))
                                .frame(width: i == page ? 16 : 6, height: 6)
                        }
                    }
                    .accessibilityHidden(true)
                }
            }
            // Wrap in ScrollView only when content overflows cap (same iOS 26.6 tap/sizing rule as QuestionCard).
            Group {
                if contentHeight > cap {
                    ScrollView { questionBody(q) }
                        .scrollBounceBehavior(.basedOnSize)
                        .frame(height: cap)
                } else {
                    questionBody(q)
                }
            }
            if let failed {
                Label { Text(verbatim: failed) } icon: { Image(systemName: "exclamationmark.triangle.fill") }
                    .font(.footnote)
                    .foregroundStyle(Palette.danger)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("form-error")
            }
            HStack {
                if page > 0 {
                    Button { withAnimation(.snappy) { page -= 1 } } label: {
                        Image(systemName: "chevron.left").font(.body.weight(.semibold)).frame(width: 44, height: 44)
                    }
                    .disabled(store.formSending)
                    .accessibilityLabel("Back")
                }
                Spacer()
                if showsNext {
                    Button(action: next) {
                        Group {
                            if store.formSending {
                                Loader(size: 18, color: .white)
                            } else {
                                Text(page == count - 1 ? "Answer" : "Next")
                            }
                        }
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(.white)
                        .padding(.horizontal, 22)
                        .frame(height: 44)
                        .background(answered(page) ? Palette.fill : Color(.systemGray3), in: Capsule())
                    }
                    .disabled(!answered(page) || store.formSending)
                    .accessibilityIdentifier("form-next")
                }
            }
        }
        .padding(14)
        .glassCard()
        .onAppear(perform: reset)
        .onChange(of: form) { _, _ in reset() }
    }

    private func questionBody(_ q: FormQuestion) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(verbatim: q.question)
                .font(.callout.weight(.semibold))
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("form-question")
            VStack(spacing: 6) {
                ForEach(Array(q.options.enumerated()), id: \.offset) { i, o in
                    option(q, index: UInt32(i + 1), o)
                }
                if !q.multi || form.requestId != nil {
                    TextField("Your answer", text: textBinding, axis: .vertical)
                        .lineLimit(1...3)
                        .focused($typing)
                        .disabled(store.formSending)
                        .submitLabel(page == count - 1 ? .send : .next)
                        .onSubmit(next)
                        .font(.callout)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .frame(minHeight: 44)
                        .background(Palette.quiet, in: RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
                        .accessibilityIdentifier("form-text")
                }
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
    }

    private func option(_ q: FormQuestion, index: UInt32, _ o: FormOption) -> some View {
        let on = picks.indices.contains(page) && picks[page].contains(index)
        return Button { pick(q, index) } label: {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: q.multi ? (on ? "checkmark.square.fill" : "square") : (on ? "largecircle.fill.circle" : "circle"))
                    .font(.body)
                    .foregroundStyle(on ? Palette.accent : Color.secondary)
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: o.label)
                        .font(.callout.weight(.medium))
                        .foregroundStyle(.primary)
                    if !o.description.isEmpty && o.description != o.label {
                        Text(verbatim: o.description)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 0)
            }
            .multilineTextAlignment(.leading)
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .frame(minHeight: 44)
            .background(on ? Palette.accent.opacity(0.14) : Palette.quiet,
                        in: RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(store.formSending)
        .accessibilityIdentifier("form-option-\(index)")
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    /// Multiple choice and own words need a button to go on; a single pick goes on by itself,
    /// except on the last question of a form that submits.
    private var showsNext: Bool {
        guard form.questions.indices.contains(page) else { return false }
        let q = form.questions[page]
        let hasText = !(texts.indices.contains(page) ? texts[page] : "").trimmingCharacters(in: .whitespaces).isEmpty
        return q.multi || hasText || page == count - 1 || store.formSending
    }

    private var textBinding: Binding<String> {
        Binding(
            get: { texts.indices.contains(page) ? texts[page] : "" },
            set: { v in
                guard texts.indices.contains(page) else { return }
                texts[page] = v
                if !v.isEmpty { picks[page] = [] }
            })
    }

    private func answered(_ i: Int) -> Bool {
        guard picks.indices.contains(i) else { return false }
        return !picks[i].isEmpty || !texts[i].trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private func pick(_ q: FormQuestion, _ index: UInt32) {
        guard picks.indices.contains(page) else { return }
        if q.multi {
            texts[page] = ""
            if let i = picks[page].firstIndex(of: index) { picks[page].remove(at: i) } else { picks[page].append(index) }
        } else {
            picks[page] = [index]
            texts[page] = ""
            typing = false
            if page < count - 1 { withAnimation(.snappy) { page += 1 } }
        }
    }

    private func next() {
        guard !store.formSending, answered(page) else { return }
        typing = false
        if page < count - 1 {
            withAnimation(.snappy) { page += 1 }
            return
        }
        guard (0..<count).allSatisfy(answered) else {
            page = (0..<count).first { !answered($0) } ?? 0
            return
        }
        let answers = (0..<count).map { i in
            let t = texts[i].trimmingCharacters(in: .whitespacesAndNewlines)
            return FormAnswer(picks: t.isEmpty ? picks[i].sorted() : [], text: t.isEmpty ? nil : t)
        }
        failed = nil
        Haptic.tap(.medium)
        Task {
            do { try await model.answerForm(answers, for: form, in: store) } catch { if store.form == form { failed = error.userMessage } }
        }
    }

    private func reset() {
        failed = nil
        page = 0
        picks = Array(repeating: [], count: count)
        texts = Array(repeating: "", count: count)
    }
}
