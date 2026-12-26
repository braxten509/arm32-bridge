// The edges of a view, and room along them.
//
// Used by programs and by every part that keeps room around a view or fills what the device covers.
//
// Main parts, in order: `EdgeInsets`, `Edge` with its two halves, `SafeAreaRegions`, and smaller helpers.

import CoreGraphics
import UIKit

@frozen
public struct EdgeInsets: Equatable {
    public var top: CGFloat
    public var leading: CGFloat
    public var bottom: CGFloat
    public var trailing: CGFloat

    @inlinable
    public init(top: CGFloat, leading: CGFloat, bottom: CGFloat, trailing: CGFloat) {
        (self.top, self.leading, self.bottom, self.trailing) = (top, leading, bottom, trailing)
    }

    @inlinable
    public init() { self.init(top: 0, leading: 0, bottom: 0, trailing: 0) }

    @usableFromInline
    package init(_all all: CGFloat) { self.init(top: all, leading: all, bottom: all, trailing: all) }
}

extension EdgeInsets: Animatable, _VectorMath {
    public typealias AnimatableData = AnimatablePair<CGFloat, AnimatablePair<CGFloat, AnimatablePair<CGFloat, CGFloat>>>
    public var animatableData: AnimatableData {
        @inlinable
        get { return .init(top, .init(leading, .init(bottom, trailing))) }
        @inlinable
        set {
            let rest = newValue.second.second
            self = .init(top: newValue.first, leading: newValue.second.first, bottom: rest.first, trailing: rest.second)
        }
    }
}

@frozen
public enum Edge: Int8, CaseIterable {
    case top, leading, bottom, trailing

    @frozen
    public struct Set: OptionSet {
        public let rawValue: Int8
        public init(rawValue: Int8) { self.rawValue = rawValue }
        public init(_ edge: Edge) { self.init(rawValue: 1 << edge.rawValue) }

        public static let top = Set(.top)
        public static let leading = Set(.leading)
        public static let bottom = Set(.bottom)
        public static let trailing = Set(.trailing)
        public static let all: Set = [.top, .leading, .bottom, .trailing]
        public static let horizontal: Set = [.leading, .trailing]
        public static let vertical: Set = [.top, .bottom]
    }
}

@frozen
public enum VerticalEdge: Int8, CaseIterable, Codable {
    case top, bottom

    @frozen
    public struct Set: OptionSet {
        public let rawValue: Int8
        public init(rawValue: Int8) { self.rawValue = rawValue }
        public init(_ edge: VerticalEdge) { self.init(rawValue: 1 << edge.rawValue) }

        public static let top = Set(.top)
        public static let bottom = Set(.bottom)
        public static let all: Set = [.top, .bottom]
    }
}

@frozen
public enum HorizontalEdge: Int8, CaseIterable, Codable {
    case leading, trailing

    @frozen
    public struct Set: OptionSet {
        public let rawValue: Int8
        public init(rawValue: Int8) { self.rawValue = rawValue }
        public init(_ edge: HorizontalEdge) { self.init(rawValue: 1 << edge.rawValue) }

        public static let leading = Set(.leading)
        public static let trailing = Set(.trailing)
        public static let all: Set = [.leading, .trailing]
    }
}

extension Edge {
    @export(implementation)
    internal init(vertical edge: VerticalEdge) { self = edge == .top ? .top : .bottom }
    @export(implementation)
    internal init(horizontal edge: HorizontalEdge) { self = edge == .leading ? .leading : .trailing }
}

@frozen
public struct SafeAreaRegions: OptionSet {
    public let rawValue: UInt
    @inlinable
    public init(rawValue: UInt) { self.rawValue = rawValue }

    public static let container = SafeAreaRegions(rawValue: 1)
    public static let keyboard = SafeAreaRegions(rawValue: 2)
    public static let all = SafeAreaRegions(rawValue: .max)
}

// MARK: Smaller helpers

extension Axis {
    public var otherAxis: Axis { return self == .horizontal ? .vertical : .horizontal }
    public var perpendicularEdges: (min: Edge, max: Edge) {
        return self == .vertical ? (.top, .bottom) : (.leading, .trailing)
    }
}

extension EdgeInsets {
    /// At least as far in on `edges` as the corners reach there.
    public func inset(by corners: RectangleCornerInsets, edges: Edge.Set = .all) -> EdgeInsets {
        var insets = self
        if edges.contains(.top) {
            insets.top = max(top, corners.topLeading.height, corners.topTrailing.height)
        }
        if edges.contains(.leading) {
            insets.leading = max(leading, corners.topLeading.width, corners.bottomLeading.width)
        }
        if edges.contains(.bottom) {
            insets.bottom = max(bottom, corners.bottomLeading.height, corners.bottomTrailing.height)
        }
        if edges.contains(.trailing) {
            insets.trailing = max(trailing, corners.topTrailing.width, corners.bottomTrailing.width)
        }
        return insets
    }

    public init(_ nsEdgeInsets: NSDirectionalEdgeInsets) {
        self.init(
            top: nsEdgeInsets.top, leading: nsEdgeInsets.leading, bottom: nsEdgeInsets.bottom,
            trailing: nsEdgeInsets.trailing)
    }

    /// The same with a change to each of the four.
    private func each(_ change: (CGFloat) -> CGFloat) -> EdgeInsets {
        return EdgeInsets(
            top: change(top), leading: change(leading), bottom: change(bottom), trailing: change(trailing))
    }

    public func rounded(
        _ rule: FloatingPointRoundingRule = .toNearestOrAwayFromZero, toMultipleOf step: CGFloat
    ) -> EdgeInsets { return step == 0 ? self : each { ($0 / step).rounded(rule) * step } }
    public func rounded(toMultipleOf step: CGFloat) -> EdgeInsets {
        return rounded(.toNearestOrAwayFromZero, toMultipleOf: step)
    }
    public mutating func round(_ rule: FloatingPointRoundingRule, toMultipleOf step: CGFloat) {
        self = rounded(rule, toMultipleOf: step)
    }
    public mutating func round(toMultipleOf step: CGFloat) { self = rounded(toMultipleOf: step) }

    public func approximates(_ other: EdgeInsets, epsilon: CGFloat) -> Bool {
        return Edge.allCases.allSatisfy { abs(self[$0] - other[$0]) < epsilon }
    }
}

extension NSDirectionalEdgeInsets {
    public init(_ edgeInsets: EdgeInsets) {
        self.init(
            top: edgeInsets.top, leading: edgeInsets.leading, bottom: edgeInsets.bottom, trailing: edgeInsets.trailing)
    }
}
