// How programs set scrolled views up: indicators, bouncing, margins, anchors and the like.
//
// Used by programs, for all scrolled views below, and by `ScrolledArea`, which reads them.
//
// Main parts, in order: `ScrollSettings` and its place among the settings, and the calls.

import CoreGraphics

/// Everything a scrolled view is told by the views above.
struct ScrollSettings {
    var legacy: _ScrollViewConfig?
    var isEnabled = true
    var isClipped = true
    var verticalIndicator = ScrollIndicatorVisibility.automatic
    var horizontalIndicator = ScrollIndicatorVisibility.automatic
    var verticalBounce = ScrollBounceBehavior.automatic
    var horizontalBounce = ScrollBounceBehavior.automatic
    var keyboard = ScrollDismissesKeyboardMode.automatic
    var contentMargins = EdgeInsets()
    var indicatorMargins = EdgeInsets()
    var initialAnchor: UnitPoint?
    var changeAnchor: UnitPoint?
    var alignmentAnchor: UnitPoint?
    var target: (any ScrollTargetBehavior)?
    var isShowingBackground = Visibility.automatic
}

private struct ScrollSettingsKey: EnvironmentKey { static var defaultValue: ScrollSettings { return .init() } }

extension EnvironmentValues {
    var scroll: ScrollSettings {
        get { return self[ScrollSettingsKey.self] }
        set { self[ScrollSettingsKey.self] = newValue }
    }
    public var isScrollEnabled: Bool {
        get { return scroll.isEnabled }
        set { scroll.isEnabled = newValue }
    }
    public var verticalScrollIndicatorVisibility: ScrollIndicatorVisibility {
        get { return scroll.verticalIndicator }
        set { scroll.verticalIndicator = newValue }
    }
    public var horizontalScrollIndicatorVisibility: ScrollIndicatorVisibility {
        get { return scroll.horizontalIndicator }
        set { scroll.horizontalIndicator = newValue }
    }
    public var verticalScrollBounceBehavior: ScrollBounceBehavior {
        get { return scroll.verticalBounce }
        set { scroll.verticalBounce = newValue }
    }
    public var horizontalScrollBounceBehavior: ScrollBounceBehavior {
        get { return scroll.horizontalBounce }
        set { scroll.horizontalBounce = newValue }
    }
    public var scrollDismissesKeyboardMode: ScrollDismissesKeyboardMode {
        get { return scroll.keyboard }
        set { scroll.keyboard = newValue }
    }
}

extension View {
    nonisolated private func scroll(_ change: @escaping (inout ScrollSettings) -> Void) -> some View {
        return modifier(_EnvironmentKeyTransformModifier(keyPath: \.scroll, transform: change))
    }

    nonisolated public func scrollDisabled(_ disabled: Bool) -> some View {
        return scroll { $0.isEnabled = $0.isEnabled && !disabled }
    }
    nonisolated public func scrollClipDisabled(_ disabled: Bool = true) -> some View {
        return scroll { $0.isClipped = !disabled }
    }
    nonisolated public func scrollIndicators(
        _ visibility: ScrollIndicatorVisibility, axes: Axis.Set = [.vertical, .horizontal]
    ) -> some View {
        return scroll {
            if axes.contains(.vertical) { $0.verticalIndicator = visibility }
            if axes.contains(.horizontal) { $0.horizontalIndicator = visibility }
        }
    }
    nonisolated public func scrollBounceBehavior(
        _ behavior: ScrollBounceBehavior, axes: Axis.Set = [.vertical]
    ) -> some View {
        return scroll {
            if axes.contains(.vertical) { $0.verticalBounce = behavior }
            if axes.contains(.horizontal) { $0.horizontalBounce = behavior }
        }
    }
    nonisolated public func scrollDismissesKeyboard(_ mode: ScrollDismissesKeyboardMode) -> some View {
        return scroll { $0.keyboard = mode }
    }
    nonisolated public func scrollContentBackground(_ visibility: Visibility) -> some View {
        return scroll { $0.isShowingBackground = visibility }
    }

    nonisolated public func defaultScrollAnchor(_ anchor: UnitPoint?) -> some View {
        return scroll { ($0.initialAnchor, $0.changeAnchor, $0.alignmentAnchor) = (anchor, anchor, anchor) }
    }
    nonisolated public func defaultScrollAnchor(_ anchor: UnitPoint?, for role: ScrollAnchorRole) -> some View {
        return scroll {
            switch role {
            case .initialOffset: $0.initialAnchor = anchor
            case .sizeChanges: $0.changeAnchor = anchor
            default: $0.alignmentAnchor = anchor
            }
        }
    }

    nonisolated public func scrollTargetBehavior(_ behavior: some ScrollTargetBehavior) -> some View {
        let change = { (settings: inout EnvironmentValues) in
            settings.scroll.target = behavior
            behavior._updateEnvironment(&settings, context: _ScrollTargetBehaviorEnvironmentContext())
        }
        return modifier(_EnvironmentKeyTransformModifier(keyPath: \.self, transform: change))
    }

    nonisolated public func contentMargins(
        _ edges: Edge.Set = .all, _ insets: EdgeInsets, for placement: ContentMarginPlacement = .automatic
    ) -> some View {
        return scroll { settings in
            for edge in Edge.allCases where edges.contains(Edge.Set(edge)) {
                if placement.kind != .indicators { settings.contentMargins[edge] = insets[edge] }
                if placement.kind != .content { settings.indicatorMargins[edge] = insets[edge] }
            }
        }
    }
    nonisolated public func contentMargins(
        _ edges: Edge.Set = .all, _ length: CGFloat?, for placement: ContentMarginPlacement = .automatic
    ) -> some View { return contentMargins(edges, EdgeInsets(_all: length ?? 0), for: placement) }
    nonisolated public func contentMargins(
        _ length: CGFloat, for placement: ContentMarginPlacement = .automatic
    ) -> some View { return contentMargins(.all, EdgeInsets(_all: length), for: placement) }

    // What the screens we stand for have no use for: they do nothing on such an iPhone either.
    @MainActor
    @preconcurrency
    public func scrollInputBehavior(_ behavior: ScrollInputBehavior, for input: ScrollInputKind) -> some View {
        return self
    }
    nonisolated public func scrollEdgeEffectStyle(_ style: ScrollEdgeEffectStyle?, for edges: Edge.Set) -> some View {
        return self
    }
    nonisolated public func scrollEdgeEffectHidden(_ hidden: Bool = true, for edges: Edge.Set = .all) -> some View {
        return self
    }
}
