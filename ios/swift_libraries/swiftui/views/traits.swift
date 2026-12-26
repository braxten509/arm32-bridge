// What a view says about itself to the one that holds it, and which way a row runs.
//
// Used by stacks, layers, pickers and lists.
//
// Main parts, in order: traits, `zIndex` and `layoutPriority`, `Axis`, and `ViewSpacing`.

import CoreGraphics

public protocol _ViewTraitKey {
    associatedtype Value
    static var defaultValue: Value { get }
}

@frozen
nonisolated public struct _TraitWritingModifier<Trait: _ViewTraitKey>: ViewModifier {
    public let value: Trait.Value
    public typealias Body = Never
    @inlinable
    nonisolated public init(value: Trait.Value) { self.value = value }

    public static func _makeView(
        modifier: _GraphValue<_TraitWritingModifier<Trait>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = Kept(value: modifier.value.value)
        return body(_Graph(), inputs).changing { item in
            var changed = item
            changed.traits[ObjectIdentifier(Trait.self)] = value
            return changed
        }
    }
}

extension View {
    @inlinable
    nonisolated public func _trait<Key: _ViewTraitKey>(_ key: Key.Type, _ value: Key.Value) -> some View {
        return modifier(_TraitWritingModifier<Key>(value: value))
    }
    @inlinable
    nonisolated public func zIndex(_ value: Double) -> some View { return _trait(ZIndexTraitKey.self, value) }
    @inlinable
    nonisolated public func layoutPriority(_ value: Double) -> some View {
        return _trait(LayoutPriorityTraitKey.self, value)
    }
}

@usableFromInline
package struct ZIndexTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Double { return 0 }
}

@usableFromInline
package struct LayoutPriorityTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Double { return 0 }
}

@frozen
public enum Axis: Int8, CaseIterable {
    case horizontal
    case vertical

    @frozen
    public struct Set: OptionSet {
        public let rawValue: Int8
        public init(rawValue: Int8) { self.rawValue = rawValue }
        public static let horizontal = Set(rawValue: 1)
        public static let vertical = Set(rawValue: 2)
    }
}

extension Axis: CustomStringConvertible {
    public var description: String { return self == .horizontal ? "horizontal" : "vertical" }
}

/// How far a view likes to be from its neighbors.
public struct ViewSpacing {
    /// The gap an iPhone leaves between most views.
    static let usual: CGFloat = 8

    /// The gap on each side that the view itself asks for, if it does.
    private var gaps: [Edge: CGFloat] = [:]

    public init() {}
    init(gap: CGFloat) { gaps = [.top: gap, .leading: gap, .bottom: gap, .trailing: gap] }

    public static let zero = ViewSpacing(gap: 0)

    private static func larger(_ first: CGFloat?, _ second: CGFloat?) -> CGFloat? {
        guard let first, let second else { return first ?? second }
        return max(first, second)
    }

    public mutating func formUnion(_ other: ViewSpacing, edges: Edge.Set = .all) {
        for edge in Edge.allCases where edges.contains(Edge.Set(edge)) {
            gaps[edge] = ViewSpacing.larger(gaps[edge], other.gaps[edge])
        }
    }

    /// Takes over the gaps on `edges` as they are.
    mutating func take(_ other: ViewSpacing, _ edges: Edge.Set) {
        for edge in Edge.allCases where edges.contains(Edge.Set(edge)) { gaps[edge] = other.gaps[edge] }
    }

    /// The same with both sides swapped, as for a view that is laid out the other way round.
    var turned: ViewSpacing {
        var turned = self
        (turned.gaps[.leading], turned.gaps[.trailing]) = (gaps[.trailing], gaps[.leading])
        return turned
    }

    public func union(_ other: ViewSpacing, edges: Edge.Set = .all) -> ViewSpacing {
        var both = self
        both.formUnion(other, edges: edges)
        return both
    }

    public func distance(to next: ViewSpacing, along axis: Axis) -> CGFloat {
        let (end, start): (Edge, Edge) = axis == .horizontal ? (.trailing, .leading) : (.bottom, .top)
        return ViewSpacing.larger(gaps[end], next.gaps[start]) ?? ViewSpacing.usual
    }
}
