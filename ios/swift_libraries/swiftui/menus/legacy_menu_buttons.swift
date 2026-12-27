// Keeps older menu buttons working through the current menu view.
//
// Used by apps built with the older menu button styles.
// Uses the same UIKit action collection as Menu.
//
// Main parts, in order: button views, configuration, and styles.

nonisolated public struct MenuButton<Label: View, Content: View>: View {
    private let label: Label
    private let content: Content
    @Environment(\.[setting: SettingKind<LegacyMenuStyleKey>()]) private var style

    public init(label: Label, @ViewBuilder content: () -> Content) {
        (self.label, self.content) = (label, content())
    }

    public var body: some View {
        let configuration = _MenuButtonStyleConfiguration(label: AnyView(label), content: AnyView(content))
        return onMain {
            style?(configuration) ?? AnyView(DefaultMenuButtonStyle()._body(configuration: configuration))
        }
    }
}

extension MenuButton where Label == Text {
    public init(_ title: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        self.init(label: Text(title), content: content)
    }

    @_disfavoredOverload public init<Title: StringProtocol>(_ title: Title, @ViewBuilder content: () -> Content) {
        self.init(label: Text(title), content: content)
    }
}

@MainActor @preconcurrency
public struct _PullDownButton<Label: View, Content: View>: View {
    private let label: Label
    private let content: Content
    public typealias Body = Never

    public init(label: Label, @ViewBuilder content: () -> Content) {
        (self.label, self.content) = (label, content())
    }

    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            make(MenuButton(label: view.value.label) { view.value.content }, "pull-down button", inputs)
        }
    }
}

extension _PullDownButton where Label == Text {
    public init(_ title: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        self.init(label: Text(title), content: content)
    }

    @_disfavoredOverload public init<Title: StringProtocol>(_ title: Title, @ViewBuilder content: () -> Content) {
        self.init(label: Text(title), content: content)
    }
}

nonisolated public struct _MenuButtonStyleConfiguration {
    @MainActor @preconcurrency public struct Label: View {
        let value: AnyView
        public typealias Body = Never

        nonisolated public init() { value = AnyView(EmptyView()) }
        nonisolated fileprivate init(value: AnyView) { self.value = value }

        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.value, "old menu label", inputs) }
        }
    }

    @MainActor @preconcurrency public struct Content: View {
        let value: AnyView
        public typealias Body = Never

        nonisolated fileprivate init(value: AnyView) { self.value = value }

        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.value, "old menu content", inputs) }
        }
    }

    public var label: Label
    public var content: Content

    public init() { self.init(label: AnyView(EmptyView()), content: AnyView(EmptyView())) }

    fileprivate init(label: AnyView, content: AnyView) {
        (self.label, self.content) = (.init(value: label), .init(value: content))
    }
}

public protocol MenuButtonStyle {
    associatedtype _Body: View
    typealias _Configuration = _MenuButtonStyleConfiguration
    @ViewBuilder func _body(configuration: _Configuration) -> _Body
}

private struct LegacyMenuStyleKey: EnvironmentKey {
    static let defaultValue: ((_MenuButtonStyleConfiguration) -> AnyView)? = nil
}

extension View {
    nonisolated public func menuButtonStyle<Style: MenuButtonStyle>(_ style: Style) -> some View {
        return environment(\.[setting: SettingKind<LegacyMenuStyleKey>()], { AnyView(style._body(configuration: $0)) })
    }
}

public struct DefaultMenuButtonStyle: MenuButtonStyle {
    public init() {}

    public func _body(configuration: _Configuration) -> some View {
        return Menu { configuration.content } label: { configuration.label }
            .menuStyle(DefaultMenuStyle())
    }
}

public struct PullDownMenuButtonStyle: MenuButtonStyle {
    public init() {}

    public func _body(configuration: _Configuration) -> some View {
        return Menu { configuration.content } label: { configuration.label }
            .menuStyle(ButtonMenuStyle())
    }
}

public struct BorderlessPullDownMenuButtonStyle: MenuButtonStyle {
    public init() {}

    public func _body(configuration: _Configuration) -> some View {
        return Menu { configuration.content } label: { configuration.label }
            .menuStyle(BorderlessButtonMenuStyle(showsMenuIndicator: false))
    }
}

public struct BorderlessButtonMenuButtonStyle: MenuButtonStyle {
    public init() {}

    public func _body(configuration: _Configuration) -> some View {
        return Menu { configuration.content } label: { configuration.label }
            .menuStyle(BorderlessButtonMenuStyle())
    }
}

public struct _TexturedPullDownMenuButtonStyle: MenuButtonStyle {
    public init() {}

    public func _body(configuration: _Configuration) -> some View {
        return Menu { configuration.content } label: { configuration.label }
            .menuStyle(BorderedButtonMenuStyle())
    }
}
