// Reports and changes the position of an older scroll view.
//
// Used by scroll gesture providers and programs with a scroll proxy.
// Uses the live scroll area for offsets and sizes.
//
// Main parts, in order: position and bounds, activity, and scrolling commands.

import UIKit

public struct _ScrollViewProxy: Equatable {
    private let area: ScrolledArea
    public let config: _ScrollViewConfig

    init(area: ScrolledArea, config: _ScrollViewConfig) {
        (self.area, self.config) = (area, config)
    }

    public var contentOffset: CGPoint {
        get { return area.view.contentOffset }
        set { setContentOffset(newValue, animated: false) }
    }

    public var minContentOffset: CGPoint {
        return CGPoint(x: area.ends(.horizontal).least, y: area.ends(.vertical).least)
    }

    public var maxContentOffset: CGPoint {
        return CGPoint(x: area.ends(.horizontal).most, y: area.ends(.vertical).most)
    }

    public var contentSize: CGSize { return area.view.contentSize }
    public var pageSize: CGSize { return area.containerSize }
    public var visibleRect: CGRect { return CGRect(origin: contentOffset, size: pageSize) }
    public var isDecelerating: Bool { return area.view.isDecelerating }
    public var isScrolling: Bool { return area.phase != .idle }
    public var isScrollingHorizontally: Bool { return area.scrolls(.horizontal) }
    public var isScrollingVertically: Bool { return area.scrolls(.vertical) }

    public func setContentOffset(_ newOffset: CGPoint, animated: Bool, completion: ((Bool) -> Void)? = nil) {
        let minimum = minContentOffset
        let maximum = maxContentOffset
        let offset = CGPoint(
            x: isScrollingHorizontally ? min(max(newOffset.x, minimum.x), maximum.x) : contentOffset.x,
            y: isScrollingVertically ? min(max(newOffset.y, minimum.y), maximum.y) : contentOffset.y)
        area.scrollFromProxy(to: offset, animated: animated, completion: completion)
    }

    public func scrollRectToVisible(_ rect: CGRect, animated: Bool, completion: ((Bool) -> Void)? = nil) {
        let visible = visibleRect
        var offset = contentOffset
        if rect.left < visible.left { offset.x = rect.left }
        else if rect.right > visible.right { offset.x = min(rect.left, rect.right - visible.size.width) }
        if rect.top < visible.top { offset.y = rect.top }
        else if rect.bottom > visible.bottom { offset.y = min(rect.top, rect.bottom - visible.size.height) }
        setContentOffset(offset, animated: animated, completion: completion)
    }

    public func contentOffsetOfNextPage(_ directions: _EventDirections) -> CGPoint {
        let minimum = minContentOffset
        let maximum = maxContentOffset
        var target = contentOffset
        if directions.contains(.left) { target.x -= pageSize.width }
        if directions.contains(.right) { target.x += pageSize.width }
        if directions.contains(.up) { target.y -= pageSize.height }
        if directions.contains(.down) { target.y += pageSize.height }
        return CGPoint(x: min(max(target.x, minimum.x), maximum.x), y: min(max(target.y, minimum.y), maximum.y))
    }

    public static func == (first: Self, second: Self) -> Bool { return first.area === second.area }
}

public struct _ContainedScrollViewKey: PreferenceKey {
    public typealias Value = _ScrollViewProxy?

    public static func reduce(value: inout Value, nextValue: () -> Value) {
        if value == nil { value = nextValue() }
    }
}
