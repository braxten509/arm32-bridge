// Shows related controls through a choice of group styles.
//
// Used by ControlGroup and its style modifiers.
// Uses HStack for the built-in layout and the environment to pass styles.
//
// Main parts, in order: configuration, style dispatch, and built-in styles.

import DeveloperToolsSupport
import UIKit

@preconcurrency @MainActor
public protocol ControlGroupStyle {
    associatedtype Body: View
    typealias Configuration = ControlGroupStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

nonisolated public struct ControlGroupStyleConfiguration {
    @MainActor @preconcurrency public struct Label: View {
        fileprivate let content: AnyView
        nonisolated fileprivate init(content: AnyView) { self.content = content }
        public typealias Body = Never

        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "controlgroup label", inputs) }
        }
    }

    @MainActor @preconcurrency public struct Content: View {
        fileprivate let content: AnyView
        nonisolated fileprivate init(content: AnyView) { self.content = content }
        public typealias Body = Never

        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "controlgroup content", inputs) }
        }
    }

    public let label: Label
    public let content: Content
}

private struct ControlGroupStyleKey: EnvironmentKey {
    static let defaultValue: (@MainActor (ControlGroupStyleConfiguration, Node) -> AnyView)? = nil
}

extension View {
    nonisolated public func controlGroupStyle<Style: ControlGroupStyle>(_ style: Style) -> some View {
        return environment(\.[setting: SettingKind<ControlGroupStyleKey>()], { configuration, node in
            var style = style
            connectProperties(of: &style, to: node)
            return AnyView(style.makeBody(configuration: configuration))
        })
    }
}

private nonisolated struct StyledControlGroup: View {
    let configuration: ControlGroupStyleConfiguration
    let usesInstalledStyle: Bool
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            var inside = inputs
            inside.environment[ControlGroupStyleKey.self] = nil
            let configuration = view.value.configuration
            let collects = inputs.environment[CollectingMenuKey.self]
            if collects { return make(configuration.content, "group actions", inside) }
            let style = view.value.usesInstalledStyle ? inputs.environment[ControlGroupStyleKey.self] : nil
            let content = inputs.node.reading {
                style?(configuration, inputs.node) ?? AnyView(
                    AutomaticControlGroupStyle().makeBody(configuration: configuration)
                )
            }
            return make(content, "styled controlgroup", inside)
        }
    }
}

nonisolated public struct ControlGroup<Content: View>: View {
    private let content: Content
    private let configured: ControlGroupStyleConfiguration?

    public init(@ViewBuilder content: () -> Content) {
        self.content = content()
        configured = nil
    }

    public init(_ configuration: ControlGroupStyleConfiguration)
    where Content == ControlGroupStyleConfiguration.Content {
        content = configuration.content
        configured = configuration
    }

    public init<Controls: View, Label: View>(
        @ViewBuilder content: () -> Controls, @ViewBuilder label: () -> Label
    ) where Content == LabeledControlGroupContent<Controls, Label> {
        self.init { LabeledControlGroupContent(controls: content(), label: label()) }
    }

    public var body: some View {
        let labeled = content as? any ControlGroupParts
        let configuration = configured ?? ControlGroupStyleConfiguration(
            label: .init(content: labeled?.groupLabel ?? AnyView(EmptyView())),
            content: .init(content: labeled?.groupControls ?? AnyView(content)))
        return StyledControlGroup(configuration: configuration, usesInstalledStyle: configured == nil)
    }
}

private protocol ControlGroupParts {
    var groupLabel: AnyView { get }
    var groupControls: AnyView { get }
}

nonisolated public struct LabeledControlGroupContent<Content: View, Label: View>: View, ControlGroupParts {
    fileprivate let controls: Content
    fileprivate let label: Label
    fileprivate var groupLabel: AnyView { return AnyView(label) }
    fileprivate var groupControls: AnyView { return AnyView(controls) }

    public var body: some View { return controls }
}

extension ControlGroup {
    public init<Controls: View>(
        _ title: LocalizedStringKey, @ViewBuilder content: () -> Controls
    ) where Content == LabeledControlGroupContent<Controls, Text> {
        self.init(content: content, label: { Text(title) })
    }

    @_disfavoredOverload public init<Controls: View, Title: StringProtocol>(
        _ title: Title, @ViewBuilder content: () -> Controls
    ) where Content == LabeledControlGroupContent<Controls, Text> {
        self.init(content: content, label: { Text(title) })
    }

    public init<Controls: View>(
        _ title: LocalizedStringKey, image: ImageResource, @ViewBuilder content: () -> Controls
    ) where Content == LabeledControlGroupContent<Controls, Label<Text, Image>> {
        self.init(content: content, label: { Label(title, image: image) })
    }

    @_disfavoredOverload public init<Controls: View, Title: StringProtocol>(
        _ title: Title, image: ImageResource, @ViewBuilder content: () -> Controls
    ) where Content == LabeledControlGroupContent<Controls, Label<Text, Image>> {
        self.init(content: content, label: { Label(title, image: image) })
    }

    public init<Controls: View>(
        _ title: LocalizedStringKey, systemImage: String, @ViewBuilder content: () -> Controls
    ) where Content == LabeledControlGroupContent<Controls, Label<Text, Image>> {
        self.init(content: content, label: { Label(title, systemImage: systemImage) })
    }

    @_disfavoredOverload public init<Controls: View, Title: StringProtocol>(
        _ title: Title, systemImage: String, @ViewBuilder content: () -> Controls
    ) where Content == LabeledControlGroupContent<Controls, Label<Text, Image>> {
        self.init(content: content, label: { Label(title, systemImage: systemImage) })
    }
}

nonisolated public struct AutomaticControlGroupStyle: ControlGroupStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        return HStack(spacing: 8) { configuration.content }
    }
}

nonisolated public struct PaletteControlGroupStyle: ControlGroupStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        return HStack(spacing: 4) { configuration.content }
            .buttonStyle(BorderedButtonStyle())
    }
}

nonisolated public struct MenuControlGroupStyle: ControlGroupStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        return Menu { configuration.content } label: { configuration.label }
    }
}

nonisolated public struct CompactMenuControlGroupStyle: ControlGroupStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        return Menu {
            configuration.content
        } label: {
            Image(systemName: "ellipsis")
        }
        .accessibilityLabel("More Controls")
    }
}

extension ControlGroupStyle where Self == AutomaticControlGroupStyle {
    public static var automatic: AutomaticControlGroupStyle { return .init() }
}

extension ControlGroupStyle where Self == PaletteControlGroupStyle {
    public static var palette: PaletteControlGroupStyle { return .init() }
}

extension ControlGroupStyle where Self == MenuControlGroupStyle {
    nonisolated public static var menu: MenuControlGroupStyle { return .init() }
}

extension ControlGroupStyle where Self == CompactMenuControlGroupStyle {
    nonisolated public static var compactMenu: CompactMenuControlGroupStyle { return .init() }
}

extension ControlGroupStyle where Self == NavigationControlGroupStyle {
    public static var navigation: NavigationControlGroupStyle { return .init() }
}
