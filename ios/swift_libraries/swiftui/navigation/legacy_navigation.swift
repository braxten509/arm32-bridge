// Adapts the older navigation view and style calls to the same page stack.
//
// Used by programs that use NavigationView.
// Uses the style environment and compact column handling.
//
// Main parts, in order: style content, NavigationView, and built-in styles.

public struct _NavigationViewStyleConfiguration {
    public let content: Content

    @preconcurrency @MainActor
    public struct Content: View {
        public typealias Body = Never
        let view: AnyView

        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return make(view.value.view, "content", inputs)
        }
    }
}

public protocol NavigationViewStyle {
    associatedtype _Body: View
    associatedtype _Body2: View = EmptyView
    @ViewBuilder func _body(configuration: _NavigationViewStyleConfiguration) -> _Body
    @ViewBuilder func _columnBasedBody(configuration: _NavigationViewStyleConfiguration) -> _Body2
}

extension NavigationViewStyle {
    public func _columnBasedBody(configuration: _NavigationViewStyleConfiguration) -> _Body2 {
        return EmptyView() as! _Body2
    }
}

private struct NavigationViewStyleKey: EnvironmentKey {
    static let defaultValue: ((_NavigationViewStyleConfiguration) -> AnyView)? = nil
}

nonisolated public struct NavigationView<Content: View>: View {
    public typealias Body = Never
    private let content: Content

    public init(@ViewBuilder content: () -> Content) { self.content = content() }

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let stack = NavigationStackContent(root: AnyView(view.value.content))
            let configuration = _NavigationViewStyleConfiguration(content: .init(view: AnyView(stack)))
            let styled = inputs.environment[NavigationViewStyleKey.self]?(configuration)
            return make(styled ?? AnyView(stack), "style", inputs)
        }
    }
}

public struct DefaultNavigationViewStyle: NavigationViewStyle {
    public init() {}
    public func _body(configuration: _NavigationViewStyleConfiguration) -> some View { return configuration.content }
    public func _columnBasedBody(configuration: _NavigationViewStyleConfiguration) -> some View {
        return configuration.content
    }
}

public struct StackNavigationViewStyle: NavigationViewStyle {
    public init() {}
    public func _body(configuration: _NavigationViewStyleConfiguration) -> some View { return configuration.content }
    public func _columnBasedBody(configuration: _NavigationViewStyleConfiguration) -> some View {
        return configuration.content
    }
}

public struct ColumnNavigationViewStyle: NavigationViewStyle {
    public init() {}
    public func _body(configuration: _NavigationViewStyleConfiguration) -> some View { return configuration.content }
    public func _columnBasedBody(configuration: _NavigationViewStyleConfiguration) -> some View {
        return configuration.content
    }
}

public struct DoubleColumnNavigationViewStyle: NavigationViewStyle {
    public init() {}
    public func _body(configuration: _NavigationViewStyleConfiguration) -> some View { return configuration.content }
    public func _columnBasedBody(configuration: _NavigationViewStyleConfiguration) -> some View {
        return configuration.content
    }
}

extension NavigationViewStyle where Self == DefaultNavigationViewStyle {
    public static var automatic: Self { return Self() }
}

extension NavigationViewStyle where Self == StackNavigationViewStyle {
    public static var stack: Self { return Self() }
}

extension NavigationViewStyle where Self == ColumnNavigationViewStyle {
    public static var columns: Self { return Self() }
}

extension View {
    nonisolated public func navigationViewStyle<Style: NavigationViewStyle>(_ style: Style) -> some View {
        return environment(
            \.[setting: SettingKind<NavigationViewStyleKey>()], { AnyView(style._body(configuration: $0)) }
        )
    }
}
