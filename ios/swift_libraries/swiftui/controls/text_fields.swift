// Edits plain strings or formatted values with a text field.
//
// Used by TextField, SecureField, and custom text field styles.
// Uses UIKit text entry and Foundation formatters.
//
// Main parts, in order: text sources, field initializers, secure entry, and style routing.

import CoreGraphics
import Foundation
import UIKit

struct TextControlSource {
    var read: () -> String
    var change: (String) -> Void
    var finish: (String) -> Void
    var keepsDraft = false

    init(_ value: Binding<String>) {
        read = { value.wrappedValue }
        change = { value.wrappedValue = $0 }
        finish = { _ in }
    }

    init<Style: ParseableFormatStyle>(_ value: Binding<Style.FormatInput>, format: Style)
    where Style.FormatOutput == String {
        read = { format.format(value.wrappedValue) }
        change = { text in
            if let parsed = try? format.parseStrategy.parse(text) { value.wrappedValue = parsed }
        }
        finish = change
        keepsDraft = true
    }

    init<Style: ParseableFormatStyle>(_ value: Binding<Style.FormatInput?>, format: Style)
    where Style.FormatOutput == String {
        read = { value.wrappedValue.map { format.format($0) } ?? "" }
        change = { text in
            value.wrappedValue = try? format.parseStrategy.parse(text)
        }
        finish = change
        keepsDraft = true
    }

    init<Value>(_ value: Binding<Value>, formatter: Formatter) {
        read = { formatter.string(for: value.wrappedValue as AnyObject) ?? "" }
        change = { _ in }
        finish = { text in
            var object: AnyObject?
            if formatter.getObjectValue(&object, for: text, errorDescription: nil), let parsed = object as? Value {
                value.wrappedValue = parsed
            }
        }
        keepsDraft = true
    }
}

nonisolated public struct TextField<Label: View>: View {
    let title: Label
    var configuration: EntryConfiguration

    fileprivate init(title: Label, configuration: EntryConfiguration) {
        (self.title, self.configuration) = (title, configuration)
    }

    nonisolated public init(text: Binding<String>, prompt: Text? = nil, @ViewBuilder label: () -> Label) {
        self.init(title: label(), configuration: .init(source: TextControlSource(text), prompt: prompt))
    }

    nonisolated public init(text: Binding<String>, prompt: Text? = nil, axis: Axis, @ViewBuilder label: () -> Label) {
        self.init(title: label(), configuration: .init(source: TextControlSource(text), prompt: prompt, axis: axis))
    }

    nonisolated public init(
        text: Binding<String>, selection: Binding<TextSelection?>, prompt: Text? = nil, axis: Axis? = nil,
        @ViewBuilder label: () -> Label
    ) {
        self.init(title: label(), configuration:
            .init(source: TextControlSource(text), prompt: prompt, axis: axis, selection: selection))
    }

    nonisolated public init<Value>(
        value: Binding<Value>, formatter: Formatter, prompt: Text? = nil, @ViewBuilder label: () -> Label
    ) {
        self.init(title: label(), configuration: .init(source: TextControlSource(value, formatter: formatter),
                                                       prompt: prompt))
    }

    nonisolated public var body: some View {
        return StyledTextEntry(title: title, entry: configuration)
    }
}

extension TextField {
    nonisolated public init<Format: ParseableFormatStyle>(
        value: Binding<Format.FormatInput>, format: Format, prompt: Text? = nil, @ViewBuilder label: () -> Label
    ) where Format.FormatOutput == String {
        self.init(title: label(), configuration: .init(source: TextControlSource(value, format: format),
                                                       prompt: prompt))
    }
}

extension TextField {
    nonisolated public init<Format: ParseableFormatStyle>(
        value: Binding<Format.FormatInput?>, format: Format, prompt: Text? = nil, @ViewBuilder label: () -> Label
    ) where Format.FormatOutput == String {
        self.init(title: label(), configuration: .init(source: TextControlSource(value, format: format),
                                                       prompt: prompt))
    }
}

extension TextField where Label == Text {
    nonisolated public init(_ title: LocalizedStringResource, text: Binding<String>) {
        self.init(text: text) { Text(verbatim: String(localized: title)) }
    }

    nonisolated public init(
        _ title: LocalizedStringKey, text: Binding<String>, prompt: Text? = nil
    ) {
        self.init(text: text, prompt: prompt) { Text(title) }
    }

    nonisolated public init(
        _ title: LocalizedStringKey, text: Binding<String>, axis: Axis
    ) {
        self.init(text: text, axis: axis) { Text(title) }
    }

    nonisolated public init(
        _ title: LocalizedStringKey, text: Binding<String>, prompt: Text?, axis: Axis
    ) {
        self.init(text: text, prompt: prompt, axis: axis) { Text(title) }
    }

    nonisolated public init(
        _ title: LocalizedStringKey, text: Binding<String>, selection: Binding<TextSelection?>,
        prompt: Text? = nil, axis: Axis? = nil
    ) {
        self.init(text: text, selection: selection, prompt: prompt, axis: axis) { Text(title) }
    }

    nonisolated public init(
        _ title: LocalizedStringKey, text: Binding<String>,
        onEditingChanged: @escaping (Bool) -> Void, onCommit: @escaping () -> Void = {}
    ) {
        self.init(text: text) { Text(title) }
        configuration.editing = onEditingChanged
        configuration.commit = onCommit
    }

    nonisolated public init<Value>(
        _ title: LocalizedStringKey, value: Binding<Value>, formatter: Formatter, prompt: Text? = nil
    ) {
        self.init(value: value, formatter: formatter, prompt: prompt) { Text(title) }
    }

    nonisolated public init<Value>(
        _ title: LocalizedStringKey, value: Binding<Value>, formatter: Formatter,
        onEditingChanged: @escaping (Bool) -> Void, onCommit: @escaping () -> Void = {}
    ) {
        self.init(value: value, formatter: formatter) { Text(title) }
        configuration.editing = onEditingChanged
        configuration.commit = onCommit
    }

    nonisolated public init<Format: ParseableFormatStyle>(
        _ title: LocalizedStringKey, value: Binding<Format.FormatInput>, format: Format, prompt: Text? = nil
    ) where Format.FormatOutput == String {
        self.init(value: value, format: format, prompt: prompt) { Text(title) }
    }

    nonisolated public init<Format: ParseableFormatStyle>(
        _ title: LocalizedStringKey, value: Binding<Format.FormatInput?>, format: Format, prompt: Text? = nil
    ) where Format.FormatOutput == String {
        self.init(value: value, format: format, prompt: prompt) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, text: Binding<String>, prompt: Text? = nil
    ) {
        self.init(text: text, prompt: prompt) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, text: Binding<String>, axis: Axis
    ) {
        self.init(text: text, axis: axis) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, text: Binding<String>, prompt: Text?, axis: Axis
    ) {
        self.init(text: text, prompt: prompt, axis: axis) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, text: Binding<String>, selection: Binding<TextSelection?>,
        prompt: Text? = nil, axis: Axis? = nil
    ) {
        self.init(text: text, selection: selection, prompt: prompt, axis: axis) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, text: Binding<String>,
        onEditingChanged: @escaping (Bool) -> Void, onCommit: @escaping () -> Void = {}
    ) {
        self.init(text: text) { Text(title) }
        configuration.editing = onEditingChanged
        configuration.commit = onCommit
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Value>(
        _ title: Title, value: Binding<Value>, formatter: Formatter, prompt: Text? = nil
    ) {
        self.init(value: value, formatter: formatter, prompt: prompt) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Value>(
        _ title: Title, value: Binding<Value>, formatter: Formatter,
        onEditingChanged: @escaping (Bool) -> Void, onCommit: @escaping () -> Void = {}
    ) {
        self.init(value: value, formatter: formatter) { Text(title) }
        configuration.editing = onEditingChanged
        configuration.commit = onCommit
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Format: ParseableFormatStyle>(
        _ title: Title, value: Binding<Format.FormatInput>, format: Format, prompt: Text? = nil
    ) where Format.FormatOutput == String {
        self.init(value: value, format: format, prompt: prompt) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Format: ParseableFormatStyle>(
        _ title: Title, value: Binding<Format.FormatInput?>, format: Format, prompt: Text? = nil
    ) where Format.FormatOutput == String {
        self.init(value: value, format: format, prompt: prompt) { Text(title) }
    }
}

nonisolated public struct SecureField<Label: View>: View {
    let title: Label
    var configuration: EntryConfiguration

    nonisolated public init(text: Binding<String>, prompt: Text? = nil, @ViewBuilder label: () -> Label) {
        title = label()
        configuration = .init(source: TextControlSource(text), prompt: prompt, secure: true)
    }

    nonisolated public var body: some View { return StyledTextEntry(title: title, entry: configuration) }
}

extension SecureField where Label == Text {
    nonisolated public init(_ title: LocalizedStringKey, text: Binding<String>, prompt: Text? = nil) {
        self.init(text: text, prompt: prompt) { Text(title) }
    }

    @_disfavoredOverload nonisolated public init<Title: StringProtocol>(
        _ title: Title, text: Binding<String>, prompt: Text? = nil
    ) {
        self.init(text: text, prompt: prompt) { Text(title) }
    }

    nonisolated public init(_ title: LocalizedStringKey, text: Binding<String>, onCommit: @escaping () -> Void) {
        self.init(text: text) { Text(title) }
        configuration.commit = onCommit
    }

    @_disfavoredOverload nonisolated public init<Title: StringProtocol>(
        _ title: Title, text: Binding<String>, onCommit: @escaping () -> Void
    ) {
        self.init(text: text) { Text(title) }
        configuration.commit = onCommit
    }
}

public protocol TextFieldStyle {
    associatedtype _Body: View
    typealias _Label = _TextFieldStyleLabel
    @ViewBuilder func _body(configuration: TextField<_Label>) -> _Body
}

nonisolated public struct _TextFieldStyleLabel: View {
    public typealias Body = Never
    let content: AnyView
    let text: Text?

    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return make(view.value.content, "field label", inputs)
    }
}

private struct TextFieldStyleSetting: EnvironmentKey {
    static let defaultValue: ((TextField<_TextFieldStyleLabel>) -> AnyView)? = nil
}

private extension EnvironmentValues {
    var installedTextFieldStyle: ((TextField<_TextFieldStyleLabel>) -> AnyView)? {
        get { self[TextFieldStyleSetting.self] }
        set { self[TextFieldStyleSetting.self] = newValue }
    }
}

extension View {
    nonisolated public func textFieldStyle<Style: TextFieldStyle>(_ style: Style) -> some View {
        return environment(\.installedTextFieldStyle, { AnyView(style._body(configuration: $0)) })
    }
}

private struct StyledTextEntry<Label: View>: View {
    let title: Label
    let entry: EntryConfiguration
    @Environment(\.installedTextFieldStyle) private var style

    var body: some View {
        let text = (title as? Text) ?? (title as? _TextFieldStyleLabel)?.text
        if let style {
            let label = _TextFieldStyleLabel(content: AnyView(title), text: text)
            style(TextField(title: label, configuration: entry)).environment(\.installedTextFieldStyle, nil)
        } else {
            NativeTextEntry(configuration: entry, title: text, border: .none)
        }
    }
}

public struct DefaultTextFieldStyle: TextFieldStyle {
    public init() {}
    public func _body(configuration: TextField<_Label>) -> _Body { return _Body(configuration: configuration) }

    @MainActor @preconcurrency public struct _Body: View {
        let configuration: TextField<_TextFieldStyleLabel>
        public var body: some View {
            NativeTextEntry(configuration: configuration.configuration, title: configuration.title.text, border: .none)
        }
    }
}

extension TextFieldStyle where Self == DefaultTextFieldStyle {
    public static var automatic: Self { return Self() }
}

public struct PlainTextFieldStyle: TextFieldStyle {
    public init() {}
    public func _body(configuration: TextField<_Label>) -> some View {
        return NativeTextEntry(configuration: configuration.configuration, title: configuration.title.text,
                               border: .none)
    }
}

extension TextFieldStyle where Self == PlainTextFieldStyle {
    public static var plain: Self { return Self() }
}

public struct RoundedBorderTextFieldStyle: TextFieldStyle {
    public init() {}
    public func _body(configuration: TextField<_Label>) -> some View {
        return NativeTextEntry(configuration: configuration.configuration, title: configuration.title.text,
                               border: .roundedRect)
    }
}

extension TextFieldStyle where Self == RoundedBorderTextFieldStyle {
    public static var roundedBorder: Self { return Self() }
}

public struct SquareBorderTextFieldStyle: TextFieldStyle {
    public init() {}
    public func _body(configuration: TextField<_Label>) -> some View {
        return NativeTextEntry(configuration: configuration.configuration, title: configuration.title.text,
                               border: .line)
    }
}

extension TextFieldStyle where Self == SquareBorderTextFieldStyle {
    public static var squareBorder: Self { return Self() }
}

public struct BorderedTextFieldStyle: TextFieldStyle {
    public init() {}
    public func _body(configuration: TextField<_Label>) -> some View {
        return NativeTextEntry(configuration: configuration.configuration, title: configuration.title.text,
                               border: .roundedRect)
    }
}

extension TextFieldStyle where Self == BorderedTextFieldStyle {
    public static var bordered: Self { return Self() }
}
