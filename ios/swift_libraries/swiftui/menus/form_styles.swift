// Shows grouped rows and dispatches a form style.
//
// Used by Form and its style modifiers.
// Uses List for the built-in layout and the environment to pass styles.
//
// Main parts, in order: configuration, style dispatch, and built-in styles.

import DeveloperToolsSupport
import UIKit

@preconcurrency @MainActor
public protocol FormStyle {
    associatedtype Body: View
    typealias Configuration = FormStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

nonisolated public struct FormStyleConfiguration {
    @MainActor @preconcurrency public struct Content: View {
        fileprivate let content: AnyView
        nonisolated fileprivate init(content: AnyView) { self.content = content }
        public typealias Body = Never

        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "form content", inputs) }
        }
    }

    public let content: Content
}

private struct FormStyleKey: EnvironmentKey {
    static let defaultValue: (@MainActor (FormStyleConfiguration, Node) -> AnyView)? = nil
}

extension View {
    nonisolated public func formStyle<Style: FormStyle>(_ style: Style) -> some View {
        return environment(\.[setting: SettingKind<FormStyleKey>()], { configuration, node in
            var style = style
            connectProperties(of: &style, to: node)
            return AnyView(style.makeBody(configuration: configuration))
        })
    }
}

private nonisolated struct StyledForm: View {
    let configuration: FormStyleConfiguration
    let usesInstalledStyle: Bool
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            var inside = inputs
            inside.environment[FormStyleKey.self] = nil
            let configuration = view.value.configuration
            let style = view.value.usesInstalledStyle ? inputs.environment[FormStyleKey.self] : nil
            let content = inputs.node.reading {
                style?(configuration, inputs.node) ?? AnyView(
                    AutomaticFormStyle().makeBody(configuration: configuration)
                )
            }
            return make(content, "styled form", inside)
        }
    }
}

nonisolated public struct Form<Content: View>: View {
    private let content: Content
    private let usesInstalledStyle: Bool

    public init(@ViewBuilder content: () -> Content) {
        self.content = content()
        usesInstalledStyle = true
    }

    public init(_ configuration: FormStyleConfiguration) where Content == FormStyleConfiguration.Content {
        content = configuration.content
        usesInstalledStyle = false
    }

    public var body: some View {
        return StyledForm(
            configuration: FormStyleConfiguration(content: .init(content: AnyView(content))),
            usesInstalledStyle: usesInstalledStyle)
    }
}

nonisolated public struct AutomaticFormStyle: FormStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return GroupedFormStyle().makeBody(configuration: configuration)
    }
}

nonisolated public struct GroupedFormStyle: FormStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return List { configuration.content }.listStyle(InsetGroupedListStyle())
    }
}

nonisolated public struct ColumnsFormStyle: FormStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return GroupedFormStyle().makeBody(configuration: configuration)
    }
}

extension FormStyle where Self == AutomaticFormStyle {
    public static var automatic: AutomaticFormStyle { return .init() }
}

extension FormStyle where Self == ColumnsFormStyle {
    public static var columns: ColumnsFormStyle { return .init() }
}

extension FormStyle where Self == GroupedFormStyle {
    nonisolated public static var grouped: GroupedFormStyle { return .init() }
}
