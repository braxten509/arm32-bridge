// Routes alternate tab styles to the tab and page containers.
//
// Used by apps with shared tab code across Apple platforms.
// Uses the current UIKit tab and page controllers.
//
// Main parts, in order: carousel, grouped and vertical page styles.

nonisolated public struct CarouselTabViewStyle: TabViewStyle {
    public init() {}

    nonisolated public static func _makeView<Selection: Hashable>(
        value: _GraphValue<_TabViewValue<Self, Selection>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeTabContainer(value.value, inputs, style: .bar)
    }
}

nonisolated public struct GroupedTabViewStyle: TabViewStyle {
    public init() {}

    nonisolated public static func _makeView<Selection: Hashable>(
        value: _GraphValue<_TabViewValue<Self, Selection>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeTabContainer(value.value, inputs, style: .sidebar)
    }
}

nonisolated public struct VerticalPageTabViewStyle: TabViewStyle {
    public init() {}

    public struct TransitionStyle: Equatable, Sendable {
        private let value: Int
        public static let automatic = Self(value: 0)
        public static let blur = Self(value: 1)
        public static let identity = Self(value: 2)
    }

    public init(transitionStyle: TransitionStyle) {}

    nonisolated public static func _makeView<Selection: Hashable>(
        value: _GraphValue<_TabViewValue<Self, Selection>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeTabContainer(value.value, inputs, style: .pages(.never, vertical: true))
    }
}
