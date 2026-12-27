// Says which ways a scroll view may be dragged, and which gestures it lets through.
//
// Used by scroll view settings and by programs' own providers.
// Uses the sizes that a scroll view's proxy tells.
//
// Main parts, in order: directions, the provider, and what a proxy says of dragging.

import CoreGraphics

public struct _EventDirections: OptionSet {
    public let rawValue: Int8
    public init(rawValue: Int8) { self.rawValue = rawValue }

    public static let left = Self(rawValue: 1)
    public static let right = Self(rawValue: 2)
    public static let up = Self(rawValue: 4)
    public static let down = Self(rawValue: 8)
    public static let horizontal: Self = [.left, .right]
    public static let vertical: Self = [.up, .down]
    public static let all: Self = [.horizontal, .vertical]
}

public protocol _ScrollViewGestureProvider {
    func scrollableDirections(proxy: _ScrollViewProxy) -> _EventDirections
    func gestureMask(proxy: _ScrollViewProxy) -> GestureMask
}

extension _ScrollViewGestureProvider {
    /// The ways along which there is more to see than fits.
    public func defaultScrollableDirections(proxy: _ScrollViewProxy) -> _EventDirections {
        var directions: _EventDirections = []
        if proxy.contentSize.width > proxy.pageSize.width { directions.formUnion(.horizontal) }
        if proxy.contentSize.height > proxy.pageSize.height { directions.formUnion(.vertical) }
        return directions
    }

    public func defaultGestureMask(proxy: _ScrollViewProxy) -> GestureMask { return .all }

    public func scrollableDirections(proxy: _ScrollViewProxy) -> _EventDirections {
        return defaultScrollableDirections(proxy: proxy)
    }

    public func gestureMask(proxy: _ScrollViewProxy) -> GestureMask { return defaultGestureMask(proxy: proxy) }
}

/// The provider of a scroll view that was given none.
struct DefaultScrollGestures: _ScrollViewGestureProvider {}

extension _ScrollViewProxy {
    public var isDragging: Bool { return isScrolling && !isDecelerating }
}
