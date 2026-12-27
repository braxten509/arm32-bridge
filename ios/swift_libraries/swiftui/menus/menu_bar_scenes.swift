// Describes a menu-bar scene, which has no window on a phone.
//
// Used by apps that share their scene declarations with macOS.
// Uses an empty scene on platforms without a menu bar.
//
// Main parts, in order: the scene, labeled initializers, and menu-bar styles.

nonisolated public struct MenuBarExtra<Label: View, Content: View>: Scene {
    private let label: Label
    private let content: Content
    private let isInserted: Binding<Bool>?

    public init(
        isInserted: Binding<Bool>, @ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label
    ) {
        (self.label, self.content, self.isInserted) = (label(), content(), isInserted)
    }

    public init(@ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label) {
        (self.label, self.content, isInserted) = (label(), content(), nil)
    }

    public var body: some Scene { return _EmptyScene() }
}

extension MenuBarExtra where Label == Text {

    public init(
        _ title: LocalizedStringKey, @ViewBuilder content: () -> Content
    ) {
        self.init(content: content, label: { Text(title) })
    }

    public init(
        _ title: LocalizedStringKey, isInserted: Binding<Bool>, @ViewBuilder content: () -> Content
    ) {
        self.init(isInserted: isInserted, content: content, label: { Text(title) })
    }

    @_disfavoredOverload public init<Title: StringProtocol>(
        _ title: Title, @ViewBuilder content: () -> Content
    ) {
        self.init(content: content, label: { Text(title) })
    }

    @_disfavoredOverload public init<Title: StringProtocol>(
        _ title: Title, isInserted: Binding<Bool>, @ViewBuilder content: () -> Content
    ) {
        self.init(isInserted: isInserted, content: content, label: { Text(title) })
    }
}

extension MenuBarExtra where Label == SwiftUI.Label<Text, Image> {

    public init(
        _ title: LocalizedStringKey, image: String, @ViewBuilder content: () -> Content
    ) {
        self.init(content: content, label: { Label(title, image: image) })
    }

    public init(
        _ title: LocalizedStringKey, image: String, isInserted: Binding<Bool>, @ViewBuilder content: () -> Content
    ) {
        self.init(isInserted: isInserted, content: content, label: { Label(title, image: image) })
    }

    @_disfavoredOverload public init<Title: StringProtocol>(
        _ title: Title, image: String, @ViewBuilder content: () -> Content
    ) {
        self.init(content: content, label: { Label(title, image: image) })
    }

    @_disfavoredOverload public init<Title: StringProtocol>(
        _ title: Title, image: String, isInserted: Binding<Bool>, @ViewBuilder content: () -> Content
    ) {
        self.init(isInserted: isInserted, content: content, label: { Label(title, image: image) })
    }
}

extension MenuBarExtra where Label == SwiftUI.Label<Text, Image> {

    public init(
        _ title: LocalizedStringKey, systemImage: String, @ViewBuilder content: () -> Content
    ) {
        self.init(content: content, label: { Label(title, systemImage: systemImage) })
    }

    public init(
        _ title: LocalizedStringKey, systemImage: String, isInserted: Binding<Bool>, @ViewBuilder content: () -> Content
    ) {
        self.init(isInserted: isInserted, content: content, label: { Label(title, systemImage: systemImage) })
    }

    @_disfavoredOverload public init<Title: StringProtocol>(
        _ title: Title, systemImage: String, @ViewBuilder content: () -> Content
    ) {
        self.init(content: content, label: { Label(title, systemImage: systemImage) })
    }

    @_disfavoredOverload public init<Title: StringProtocol>(
        _ title: Title, systemImage: String, isInserted: Binding<Bool>, @ViewBuilder content: () -> Content
    ) {
        self.init(isInserted: isInserted, content: content, label: { Label(title, systemImage: systemImage) })
    }
}

public struct _MenuBarExtraValue<Style: MenuBarExtraStyle> {}

public protocol MenuBarExtraStyle {
    associatedtype _Body: View
    func _makeMenuBarExtra(_ value: _MenuBarExtraValue<Self>) -> _MenuBarExtraValue<Self>
}

private struct MenuBarStyleKey: EnvironmentKey {
    static let defaultValue: (any MenuBarExtraStyle)? = nil
}

extension Scene {
    nonisolated public func menuBarExtraStyle<Style: MenuBarExtraStyle>(_ style: Style) -> some Scene {
        return modifier(_EnvironmentKeyWritingModifier(
            keyPath: \.[setting: SettingKind<MenuBarStyleKey>()], value: Optional<any MenuBarExtraStyle>.some(style)))
    }
}

public struct AutomaticMenuBarExtraStyle: MenuBarExtraStyle {
    public typealias _Body = Never

    public init() {}

    public func _makeMenuBarExtra(_ value: _MenuBarExtraValue<Self>) -> _MenuBarExtraValue<Self> {
        return value
    }
}

extension MenuBarExtraStyle where Self == AutomaticMenuBarExtraStyle {
    public static var automatic: AutomaticMenuBarExtraStyle { return .init() }
}

public struct PullDownMenuBarExtraStyle: MenuBarExtraStyle {
    public typealias _Body = Never

    public init() {}

    public func _makeMenuBarExtra(_ value: _MenuBarExtraValue<Self>) -> _MenuBarExtraValue<Self> {
        return value
    }
}

extension MenuBarExtraStyle where Self == PullDownMenuBarExtraStyle {
    public static var menu: PullDownMenuBarExtraStyle { return .init() }
}

public struct WindowMenuBarExtraStyle: MenuBarExtraStyle {
    public typealias _Body = Never

    public init() {}

    public func _makeMenuBarExtra(_ value: _MenuBarExtraValue<Self>) -> _MenuBarExtraValue<Self> {
        return value
    }
}

extension MenuBarExtraStyle where Self == WindowMenuBarExtraStyle {
    public static var window: WindowMenuBarExtraStyle { return .init() }
}
