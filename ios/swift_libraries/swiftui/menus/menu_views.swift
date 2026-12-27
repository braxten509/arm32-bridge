// Shows a menu label and builds its actions with the current menu style.
//
// Used by menus in toolbars, groups, and other menus.
// Uses UIKit menus and SwiftUI's environment for style and order.
//
// Main parts, in order: menu values, style configuration, and menu settings.

import DeveloperToolsSupport
import Foundation
import UIKit

nonisolated public struct Menu<Label: View, Content: View>: View {
    private let label: Label
    private let content: Content
    private let primaryAction: (() -> Void)?
    private let usesInstalledStyle: Bool

    public init(@ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label) {
        self.init(content: content(), label: label(), primaryAction: nil, usesInstalledStyle: true)
    }

    public init(
        @ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label, primaryAction: @escaping () -> Void
    ) {
        self.init(content: content(), label: label(), primaryAction: primaryAction, usesInstalledStyle: true)
    }

    private init(content: Content, label: Label, primaryAction: (() -> Void)?, usesInstalledStyle: Bool) {
        (self.content, self.label, self.primaryAction) = (content, label, primaryAction)
        self.usesInstalledStyle = usesInstalledStyle
    }

    public var body: some View {
        StyledMenu(
            configuration: MenuStyleConfiguration(
                label: .init(content: AnyView(label)), content: .init(content: AnyView(content)),
                primaryAction: primaryAction),
            usesInstalledStyle: usesInstalledStyle)
    }
}

extension Menu where Label == Text {
    public init(_ title: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        self.init(content: content, label: { Text(title) })
    }

    @_disfavoredOverload
    public init<Title: StringProtocol>(_ title: Title, @ViewBuilder content: () -> Content) {
        self.init(content: content, label: { Text(title) })
    }

    public init(_ title: LocalizedStringKey, @ViewBuilder content: () -> Content, primaryAction: @escaping () -> Void) {
        self.init(content: content, label: { Text(title) }, primaryAction: primaryAction)
    }

    @_disfavoredOverload
    public init<Title: StringProtocol>(
        _ title: Title, @ViewBuilder content: () -> Content, primaryAction: @escaping () -> Void
    ) {
        self.init(content: content, label: { Text(title) }, primaryAction: primaryAction)
    }
}

extension Menu where Label == SwiftUI.Label<Text, Image> {
    public init(_ title: LocalizedStringKey, image: ImageResource, @ViewBuilder content: () -> Content) {
        self.init(content: content, label: { Label(title, image: image) })
    }

    @_disfavoredOverload
    public init<Title: StringProtocol>(_ title: Title, image: ImageResource, @ViewBuilder content: () -> Content) {
        self.init(content: content, label: { Label(title, image: image) })
    }

    public init(
        _ title: LocalizedStringKey, image: ImageResource, @ViewBuilder content: () -> Content,
        primaryAction: @escaping () -> Void
    ) {
        self.init(content: content, label: { Label(title, image: image) }, primaryAction: primaryAction)
    }

    public init(_ title: LocalizedStringKey, systemImage: String, @ViewBuilder content: () -> Content) {
        self.init(content: content, label: { Label(title, systemImage: systemImage) })
    }

    @_disfavoredOverload
    public init<Title: StringProtocol>(_ title: Title, systemImage: String, @ViewBuilder content: () -> Content) {
        self.init(content: content, label: { Label(title, systemImage: systemImage) })
    }

    public init(
        _ title: LocalizedStringKey, systemImage: String, @ViewBuilder content: () -> Content,
        primaryAction: @escaping () -> Void
    ) {
        self.init(content: content, label: { Label(title, systemImage: systemImage) }, primaryAction: primaryAction)
    }
}

extension Menu where Label == MenuStyleConfiguration.Label, Content == MenuStyleConfiguration.Content {
    public init(_ configuration: MenuStyleConfiguration) {
        self.init(
            content: configuration.content, label: configuration.label,
            primaryAction: configuration.primaryAction, usesInstalledStyle: false)
    }
}

@preconcurrency @MainActor
public protocol MenuStyle {
    associatedtype Body: View
    typealias Configuration = MenuStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

nonisolated public struct MenuStyleConfiguration {
    @MainActor @preconcurrency public struct Label: View {
        let content: AnyView
        nonisolated init(content: AnyView) { self.content = content }
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "menu label", inputs) }
        }
    }

    @MainActor @preconcurrency public struct Content: View {
        let content: AnyView
        nonisolated init(content: AnyView) { self.content = content }
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "menu content", inputs) }
        }
    }

    let label: Label
    let content: Content
    let primaryAction: (() -> Void)?
}

private enum MenuTreatment {
    case automatic, button, borderless(Bool), bordered

    var isBordered: Bool {
        if case .bordered = self { return true }
        return false
    }

    func showsIndicator(_ visibility: Visibility) -> Bool {
        if visibility != .automatic { return visibility == .visible }
        switch self {
        case .automatic: return false
        case .button, .bordered: return true
        case let .borderless(shows): return shows
        }
    }
}

private nonisolated struct StyledMenu: View {
    let configuration: MenuStyleConfiguration
    let usesInstalledStyle: Bool
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let menu = view.value
            if menu.usesInstalledStyle, !inputs.environment[CollectingMenuKey.self],
                let style = inputs.environment[MenuStyleKey.self] {
                var inside = inputs
                inside.environment[MenuStyleKey.self] = nil
                let styled = inputs.node.reading { style(menu.configuration) }
                return make(styled, "styled menu", inside)
            }
            return make(MenuSurface(configuration: menu.configuration, treatment: .automatic), "menu surface", inputs)
        }
    }
}

private nonisolated struct MenuSurface: View {
    let configuration: MenuStyleConfiguration
    let treatment: MenuTreatment
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let value = view.value
            let config = value.configuration
            let made = makeMenuContent(config.content, "actions", inputs)
            let text = presentationLabelPart(Text.self, in: config.label)
            if inputs.environment[CollectingMenuKey.self] {
                let image = presentationLabelPart(Image.self, in: config.label)
                return _ViewOutputs {
                    let menu = UIMenu(
                        title: text?._resolveText(in: inputs.environment) ?? "",
                        image: image?.resolved(inputs.environment),
                        children: nativeMenuElements(made))
                    return menuEntry(menu).items()
                }
            }
            let showsIndicator = value.treatment.showsIndicator(inputs.environment.menuIndicatorVisibility)
            return make(NativeMenuLabel(
                elements: { nativeMenuElements(made) }, primaryAction: config.primaryAction, title: text
            ) {
                HStack(spacing: 5) {
                    config.label
                    if showsIndicator {
                        Image(systemName: "chevron.down").font(.caption)
                    }
                }
                .foregroundStyle(TintShapeStyle())
                .padding(.horizontal, value.treatment.isBordered ? 10 : 0)
                .padding(.vertical, value.treatment.isBordered ? 5 : 0)
                .background {
                    if value.treatment.isBordered {
                        RoundedRectangle(cornerRadius: 6).fill(Color(uiColor: .secondarySystemFill))
                    }
                }
            }, "shown menu", inputs)
        }
    }
}

nonisolated public struct DefaultMenuStyle: MenuStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return MenuSurface(configuration: configuration, treatment: .automatic)
    }
}

nonisolated public struct ButtonMenuStyle: MenuStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return MenuSurface(configuration: configuration, treatment: .button)
    }
}

nonisolated public struct BorderlessButtonMenuStyle: MenuStyle {
    private let showsMenuIndicator: Bool
    public init() { self.init(showsMenuIndicator: true) }
    public init(showsMenuIndicator: Bool) { self.showsMenuIndicator = showsMenuIndicator }
    public func makeBody(configuration: Configuration) -> some View {
        return MenuSurface(configuration: configuration, treatment: .borderless(showsMenuIndicator))
    }
}

public struct MenuOrder: Hashable, Sendable {
    private let order: Int
    public static let automatic = Self(order: 0)
    public static let priority = Self(order: 1)
    public static let fixed = Self(order: 2)

    var nativeOrder: UIContextMenuConfiguration.ElementOrder {
        switch self {
        case .priority: return .priority
        case .fixed: return .fixed
        default: return .automatic
        }
    }
}

private struct MenuStyleKey: EnvironmentKey {
    static let defaultValue: (@MainActor (MenuStyleConfiguration) -> AnyView)? = nil
}

private struct MenuOrderKey: EnvironmentKey { static let defaultValue = MenuOrder.automatic }
private struct MenuIndicatorKey: EnvironmentKey { static let defaultValue = Visibility.automatic }

extension EnvironmentValues {
    public var menuOrder: MenuOrder { return self[MenuOrderKey.self] }
    public var menuIndicatorVisibility: Visibility { return self[MenuIndicatorKey.self] }
}

extension View {
    nonisolated public func menuStyle<Style: MenuStyle>(_ style: Style) -> some View {
        return environment(\.[setting: SettingKind<MenuStyleKey>()], { AnyView(style.makeBody(configuration: $0)) })
    }

    nonisolated public func menuOrder(_ order: MenuOrder) -> some View {
        return environment(\.[setting: SettingKind<MenuOrderKey>()], order)
    }

    nonisolated public func menuIndicator(_ visibility: Visibility) -> some View {
        return environment(\.[setting: SettingKind<MenuIndicatorKey>()], visibility)
    }
}

nonisolated public struct BorderedButtonMenuStyle: MenuStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        return MenuSurface(configuration: configuration, treatment: .bordered)
    }
}

extension MenuStyle where Self == DefaultMenuStyle {
    public static var automatic: DefaultMenuStyle { return .init() }
}

extension MenuStyle where Self == ButtonMenuStyle {
    nonisolated public static var button: ButtonMenuStyle { return .init() }
}

extension MenuStyle where Self == BorderlessButtonMenuStyle {
    nonisolated public static var borderlessButton: BorderlessButtonMenuStyle { return .init() }
}

extension MenuStyle where Self == BorderedButtonMenuStyle {
    public static var borderedButton: BorderedButtonMenuStyle { return .init() }
}
