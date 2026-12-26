// Shows a plain or attributed text editor with an installed style.
//
// Used by TextEditor and its built-in styles.
// Uses the shared UIKit text view for editing.
//
// Main parts, in order: editor values, styles, and input borders.

import CoreGraphics
import Foundation
import UIKit

nonisolated public struct TextEditor: View {
    private let entry: NativeTextArea

    nonisolated public init(text: Binding<String>) {
        entry = NativeTextArea(configuration: .init(source: TextControlSource(text)))
    }

    nonisolated public init(text: Binding<String>, selection: Binding<TextSelection?>) {
        entry = NativeTextArea(configuration: .init(source: TextControlSource(text), selection: selection))
    }

    nonisolated public init(text: Binding<AttributedString>, selection: Binding<AttributedTextSelection>? = nil) {
        entry = NativeTextArea(rich: text, richSelection: selection)
    }

    nonisolated public var body: some View { return StyledTextEditor(entry: entry) }
}

@preconcurrency @MainActor public protocol TextEditorStyle {
    associatedtype Body: View
    typealias Configuration = TextEditorStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

public struct TextEditorStyleConfiguration {
    let editor: NativeTextArea
}

private struct TextEditorStyleSetting: EnvironmentKey {
    static let defaultValue: (@MainActor (TextEditorStyleConfiguration) -> AnyView)? = nil
}

private extension EnvironmentValues {
    var installedTextEditorStyle: (@MainActor (TextEditorStyleConfiguration) -> AnyView)? {
        get { self[TextEditorStyleSetting.self] }
        set { self[TextEditorStyleSetting.self] = newValue }
    }
}

extension View {
    nonisolated public func textEditorStyle(_ style: some TextEditorStyle) -> some View {
        return environment(\.installedTextEditorStyle, { AnyView(style.makeBody(configuration: $0)) })
    }
}

private struct StyledTextEditor: View {
    let entry: NativeTextArea
    @Environment(\.installedTextEditorStyle) private var style

    var body: some View {
        if let style {
            style(.init(editor: entry)).environment(\.installedTextEditorStyle, nil)
        } else {
            entry
        }
    }
}

@MainActor @preconcurrency public struct AutomaticTextEditorStyle: TextEditorStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> Body { return Body(editor: configuration.editor) }

    @MainActor @preconcurrency public struct Body: View {
        let editor: NativeTextArea
        public var body: some View { editor }
    }
}

nonisolated public struct PlainTextEditorStyle: TextEditorStyle {
    nonisolated public init() {}
    nonisolated public func makeBody(configuration: Configuration) -> Body {
        return Body(editor: configuration.editor)
    }

    @MainActor @preconcurrency public struct Body: View {
        let editor: NativeTextArea
        public var body: some View { editor }
    }
}

nonisolated public struct RoundedBorderTextEditorStyle: TextEditorStyle {
    nonisolated public init() {}
    nonisolated public func makeBody(configuration: Configuration) -> some View {
        var editor = configuration.editor
        editor.bordered = true
        return editor
    }
}

extension TextEditorStyle where Self == AutomaticTextEditorStyle {
    public static var automatic: Self { return Self() }
}

extension TextEditorStyle where Self == PlainTextEditorStyle {
    nonisolated public static var plain: Self { return Self() }
}

extension TextEditorStyle where Self == RoundedBorderTextEditorStyle {
    nonisolated public static var roundedBorder: Self { return Self() }
}

public struct TextInputBorderShape: Sendable, Equatable, InsettableShape {
    private let kind: UInt8
    public static var automatic: Self { return Self(kind: 0) }
    public static var capsule: Self { return Self(kind: 1) }
    public static var roundedRectangle: Self { return Self(kind: 2) }
    nonisolated public func path(in rect: CGRect) -> Path {
        let radius = min(rect.size.width, rect.size.height) / 2
        return Path(roundedRect: rect, cornerRadius: max(0, kind == 1 ? radius : min(radius, 8)))
    }

    nonisolated public func inset(by amount: CGFloat) -> some InsettableShape {
        return _Inset(base: self, amount: amount)
    }

    @frozen @usableFromInline internal struct _Inset: InsettableShape {
        @usableFromInline var base: TextInputBorderShape
        @usableFromInline var amount: CGFloat
        @usableFromInline init(base: TextInputBorderShape, amount: CGFloat) {
            (self.base, self.amount) = (base, amount)
        }

        @usableFromInline nonisolated func path(in rect: CGRect) -> Path {
            return base.path(in: CGRect(rect.left + amount, rect.top + amount,
                                       max(0, rect.size.width - 2 * amount), max(0, rect.size.height - 2 * amount)))
        }

        @usableFromInline nonisolated var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }
        @usableFromInline var animatableData: CGFloat {
            get { return amount }
            set { amount = newValue }
        }

        @usableFromInline nonisolated func inset(by amount: CGFloat) -> Self {
            return Self(base: base, amount: self.amount + amount)
        }
    }
}

private struct TextInputBorderSetting: EnvironmentKey {
    static let defaultValue = TextInputBorderShape.automatic
}

extension EnvironmentValues {
    var installedTextInputBorder: TextInputBorderShape {
        get { self[TextInputBorderSetting.self] }
        set { self[TextInputBorderSetting.self] = newValue }
    }
}

extension View {
    nonisolated public func textInputBorderShape(_ shape: TextInputBorderShape) -> some View {
        return environment(\.installedTextInputBorder, shape)
    }
}
