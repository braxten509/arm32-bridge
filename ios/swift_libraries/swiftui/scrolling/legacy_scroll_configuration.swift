// Holds the options supplied to the older scroll view.
//
// Used by scroll views, page views, and scroll gesture providers.
// Uses the same offsets and edge insets as the rest of the scroll engine.
//
// Main parts, in order: scroll configuration and animation settings.

import CoreGraphics

public struct _ScrollViewConfig {
    public static let decelerationRateNormal = 0.998
    public static let decelerationRateFast = 0.99

    public enum ContentOffset {
        case initially(CGPoint)
        case binding(Binding<CGPoint>)
    }

    public var contentOffset: ContentOffset = .initially(.zero)
    public var contentInsets = EdgeInsets()
    public var decelerationRate = decelerationRateNormal
    public var alwaysBounceVertical = false
    public var alwaysBounceHorizontal = false
    public var gestureProvider: any _ScrollViewGestureProvider = DefaultScrollGestures()
    public var stopDraggingImmediately = false
    public var isScrollEnabled = true
    public var showsHorizontalIndicator = true
    public var showsVerticalIndicator = true
    public var indicatorInsets = EdgeInsets()

    public init() {}
}

public enum _ScrollViewAnimationMode: Hashable {
    case never, discreteChanges, always
}

private struct ScrollViewAnimationKey: TransactionKey {
    static let defaultValue = _ScrollViewAnimationMode.discreteChanges
}

extension Transaction {
    public var _scrollViewAnimates: _ScrollViewAnimationMode {
        get { return self[ScrollViewAnimationKey.self] }
        set { self[ScrollViewAnimationKey.self] = newValue }
    }
}

struct LegacyScroll {
    let config: _ScrollViewConfig
    let decelerationTarget: (CGPoint, CGPoint, _Velocity<CGSize>, CGSize) -> CGPoint?
}
