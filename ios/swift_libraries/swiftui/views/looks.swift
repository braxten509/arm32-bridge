// How a finished view is shown: how clear, and what else needs no layout of its own.
//
// Used by programs' views and by transitions. Uses `Look`, which reaches every part below.
//
// Main parts, in order: opacity, and calls that need nothing done here.

@frozen
nonisolated public struct _OpacityEffect: ViewModifier, Animatable, Equatable {
    public var opacity: Double
    public typealias Body = Never
    @inlinable
    nonisolated public init(opacity: Double) { self.opacity = opacity }
    public static func _makeView(
        modifier: _GraphValue<_OpacityEffect>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let opacity = moved(modifier.value, inputs, "opacity").opacity
        return body(_Graph(), inputs).changing { $0.looking { look, _ in look.opacity *= opacity } }
    }
    nonisolated public var animatableData: Double {
        get { return opacity }
        set { opacity = newValue }
    }
}

extension View {
    @inlinable
    nonisolated public func opacity(_ opacity: Double) -> some View {
        return modifier(_OpacityEffect(opacity: opacity))
    }
}

// MARK: Calls that need nothing done here

extension View {
    nonisolated public func statusBar(hidden: Bool) -> some View { return _statusBar(hidden: hidden) }
    nonisolated public func persistentSystemOverlays(_ visibility: Visibility) -> some View {
        return modifier(NavigationChromeModifier { chrome, _ in chrome.hidesOverlays = visibility == .hidden })
    }
    nonisolated public func defersSystemGestures(on edges: Edge.Set) -> some View { return self }
    nonisolated public func navigationBarHidden(_ hidden: Bool) -> some View {
        return navigationBarVisibility(hidden ? .hidden : .visible, [.navigationBar])
    }
}
