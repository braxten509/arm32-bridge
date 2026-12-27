// Shows links that ask for help, text, or the app's settings.
//
// Used by app menus and controls.
// Uses the environment to open help and a presented text field to submit a value.
//
// Main parts, in order: help, text input, and settings.

import Foundation

@MainActor @preconcurrency
public struct HelpLink: View {
    private let action: (() -> Void)?
    private let destination: URL?
    @Environment(\.openURL) private var openURL

    public init(action: @escaping () -> Void) { (self.action, destination) = (action, nil) }
    public init(destination: URL) { (action, self.destination) = (nil, destination) }

    public var body: some View {
        return Button {
            if let destination { openURL(destination) } else { action?() }
        } label: {
            Image(systemName: "questionmark.circle").accessibilityLabel("Help")
        }
    }
}

nonisolated public struct TextFieldLink<Label: View>: View {
    private let label: Label
    private let prompt: Text?
    private let onSubmit: (String) -> Void
    @State private var editing = false
    @State private var text = ""

    public init(prompt: Text? = nil, @ViewBuilder label: () -> Label, onSubmit: @escaping (String) -> Void) {
        (self.label, self.prompt, self.onSubmit) = (label(), prompt, onSubmit)
    }

    public var body: some View {
        return Button(action: { text = ""; editing = true }, label: { label })
            .sheet(isPresented: $editing) {
                VStack(spacing: 14) {
                    TextField(text: $text, prompt: prompt) { Text("Text") }
                        .textFieldStyle(.roundedBorder)
                        .onSubmit(submit)
                    HStack {
                        Button("Cancel", role: .cancel) { editing = false }
                        Spacer()
                        Button("Done", action: submit)
                    }
                }
                .padding(20)
                .presentationDetents([.medium])
            }
    }

    private func submit() {
        guard editing else { return }
        editing = false
        onSubmit(text)
    }
}

extension TextFieldLink where Label == Text {
    public init(_ titleKey: LocalizedStringKey, prompt: Text? = nil, onSubmit: @escaping (String) -> Void) {
        self.init(prompt: prompt, label: { Text(titleKey) }, onSubmit: onSubmit)
    }

    @_disfavoredOverload public init<Title: StringProtocol>(
        _ title: Title, prompt: Text? = nil, onSubmit: @escaping (String) -> Void
    ) {
        self.init(prompt: prompt, label: { Text(title) }, onSubmit: onSubmit)
    }
}

nonisolated public struct SettingsLink<Label: View>: View {
    private let label: Label

    public init() where Label == DefaultSettingsLinkLabel { label = DefaultSettingsLinkLabel() }
    public init(@ViewBuilder label: () -> Label) { self.label = label() }
    public var body: some View { return label.disabled(true) }
}

nonisolated public struct DefaultSettingsLinkLabel: View {
    public var body: some View { return Label("Settings", systemImage: "gear") }
}
