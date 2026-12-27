// Keeps a scene's window toolbar style with its inherited settings.
//
// Used by scene and window toolbar modifiers.
// Uses the graph inputs so an embedded scene inherits its toolbar style.
//
// Main parts, in order: style inputs, built-in styles, and modifiers.

public protocol WindowToolbarStyle {
    associatedtype _Body: View
}

private struct HostWindowToolbarStyle: EnvironmentKey {
    static let defaultValue: any WindowToolbarStyle = DefaultWindowToolbarStyle()
}

extension WindowToolbarStyle {
    public static func _makeInputs(style: _GraphValue<Self>, inputs: inout _GraphInputs) {
        inputs.environment[HostWindowToolbarStyle.self] = style.value
    }
}

public struct DefaultWindowToolbarStyle: WindowToolbarStyle {
    public typealias _Body = Never
    public init() {}
}

public struct ExpandedWindowToolbarStyle: WindowToolbarStyle {
    public typealias _Body = Never
    public init() {}
}

public struct UnifiedWindowToolbarStyle: WindowToolbarStyle {
    public typealias _Body = Never
    let showsTitle: Bool
    public init() { self.init(showsTitle: true) }
    public init(showsTitle: Bool) { self.showsTitle = showsTitle }
}

public struct UnifiedCompactWindowToolbarStyle: WindowToolbarStyle {
    public typealias _Body = Never
    let showsTitle: Bool
    public init() { self.init(showsTitle: true) }
    public init(showsTitle: Bool) { self.showsTitle = showsTitle }
}

extension WindowToolbarStyle where Self == DefaultWindowToolbarStyle {
    public static var automatic: Self { return Self() }
}

extension WindowToolbarStyle where Self == ExpandedWindowToolbarStyle {
    public static var expanded: Self { return Self() }
}

extension WindowToolbarStyle where Self == UnifiedWindowToolbarStyle {
    public static var unified: Self { return Self() }
    public static func unified(showsTitle: Bool) -> Self { return Self(showsTitle: showsTitle) }
}

extension WindowToolbarStyle where Self == UnifiedCompactWindowToolbarStyle {
    public static var unifiedCompact: Self { return Self() }
    public static func unifiedCompact(showsTitle: Bool) -> Self { return Self(showsTitle: showsTitle) }
}

extension Scene {
    nonisolated public func windowToolbarStyle<Style: WindowToolbarStyle>(_ style: Style) -> some Scene {
        return modifier(
            _EnvironmentKeyWritingModifier(
                keyPath: \.[setting: SettingKind<HostWindowToolbarStyle>()], value: style as any WindowToolbarStyle
            )
        )
    }
}

extension View {
    nonisolated public func presentedWindowToolbarStyle<Style: WindowToolbarStyle>(_ style: Style) -> some View {
        return environment(\.[setting: SettingKind<HostWindowToolbarStyle>()], style as any WindowToolbarStyle)
    }
}
