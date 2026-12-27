// Shows a labeled group of views and dispatches a group box style.
//
// Used by GroupBox and its style modifiers.
// Uses VStack for the built-in layout and the environment to pass styles.
//
// Main parts, in order: configuration, style dispatch, and built-in styles.

import DeveloperToolsSupport
import UIKit

@preconcurrency @MainActor
public protocol GroupBoxStyle {
    associatedtype Body: View
    typealias Configuration = GroupBoxStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

nonisolated public struct GroupBoxStyleConfiguration {
    @MainActor @preconcurrency public struct Label: View {
        fileprivate let content: AnyView
        nonisolated fileprivate init(content: AnyView) { self.content = content }
        public typealias Body = Never

        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "groupbox label", inputs) }
        }
    }

    @MainActor @preconcurrency public struct Content: View {
        fileprivate let content: AnyView
        nonisolated fileprivate init(content: AnyView) { self.content = content }
        public typealias Body = Never

        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "groupbox content", inputs) }
        }
    }

    public let label: Label
    public let content: Content
}

private struct GroupBoxStyleKey: EnvironmentKey {
    static let defaultValue: (@MainActor (GroupBoxStyleConfiguration, Node) -> AnyView)? = nil
}

extension View {
    nonisolated public func groupBoxStyle<Style: GroupBoxStyle>(_ style: Style) -> some View {
        return environment(\.[setting: SettingKind<GroupBoxStyleKey>()], { configuration, node in
            var style = style
            connectProperties(of: &style, to: node)
            return AnyView(style.makeBody(configuration: configuration))
        })
    }
}

private nonisolated struct StyledGroupBox: View {
    let configuration: GroupBoxStyleConfiguration
    let usesInstalledStyle: Bool
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            var inside = inputs
            inside.environment[GroupBoxStyleKey.self] = nil
            let configuration = view.value.configuration
            let style = view.value.usesInstalledStyle ? inputs.environment[GroupBoxStyleKey.self] : nil
            let content = inputs.node.reading {
                style?(configuration, inputs.node) ?? AnyView(
                    DefaultGroupBoxStyle().makeBody(configuration: configuration)
                )
            }
            return make(content, "styled groupbox", inside)
        }
    }
}

nonisolated public struct GroupBox<Label: View, Content: View>: View {
    private let label: Label
    private let content: Content
    private let usesInstalledStyle: Bool

    public init(label: Label, @ViewBuilder content: () -> Content) {
        (self.label, self.content, usesInstalledStyle) = (label, content(), true)
    }

    public init(@ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label) {
        self.init(label: label(), content: content)
    }

    public var body: some View {
        return StyledGroupBox(
            configuration: GroupBoxStyleConfiguration(
                label: .init(content: AnyView(label)), content: .init(content: AnyView(content))),
            usesInstalledStyle: usesInstalledStyle)
    }
}

extension GroupBox where Label == GroupBoxStyleConfiguration.Label, Content == GroupBoxStyleConfiguration.Content {
    public init(_ configuration: GroupBoxStyleConfiguration) {
        (label, content, usesInstalledStyle) = (configuration.label, configuration.content, false)
    }
}

extension GroupBox where Label == EmptyView {
    public init(@ViewBuilder content: () -> Content) { self.init(label: EmptyView(), content: content) }
}

extension GroupBox where Label == Text {
    public init(_ title: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        self.init(label: Text(title), content: content)
    }

    @_disfavoredOverload public init<Title: StringProtocol>(_ title: Title, @ViewBuilder content: () -> Content) {
        self.init(label: Text(title), content: content)
    }
}

nonisolated public struct DefaultGroupBoxStyle: GroupBoxStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        return VStack(alignment: .leading, spacing: 8) {
            configuration.label.font(.headline)
            configuration.content
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 10).fill(Color(uiColor: .secondarySystemGroupedBackground)))
    }
}

extension GroupBoxStyle where Self == DefaultGroupBoxStyle {
    public static var automatic: DefaultGroupBoxStyle { return .init() }
}
