// The lines by which views next to and on top of each other are lined up.
//
// Used by stacks and frames, and by programs that make lines of their own.
//
// Main parts, in order: `AlignmentID` and its numbers, a view's measures, the two kinds of alignment
// with the usual lines, and both together.

import CoreGraphics

public protocol AlignmentID {
    static func defaultValue(in context: ViewDimensions) -> CGFloat
    static func _combineExplicit(childValue: CGFloat, _ number: Int, into parentValue: inout CGFloat?)
}

extension AlignmentID {
    /// Several views in one that each say where the line is: it lies in their middle.
    public static func _combineExplicit(childValue: CGFloat, _ number: Int, into parentValue: inout CGFloat?) {
        guard let known = parentValue else {
            parentValue = childValue
            return
        }
        parentValue = (known * CGFloat(number) + childValue) / CGFloat(number + 1)
    }
}

/// An alignment as a number, since programs keep it in one word.
@frozen
public struct AlignmentKey: Hashable, Comparable {
    private let bits: UInt
    nonisolated(unsafe) private static var known: [any AlignmentID.Type] = []

    init(_ identifier: any AlignmentID.Type, isVertical: Bool) {
        let place = AlignmentKey.known.firstIndex { $0 == identifier } ?? AlignmentKey.known.count
        if place == AlignmentKey.known.count { AlignmentKey.known.append(identifier) }
        bits = UInt(place) * 2 + (isVertical ? 1 : 0)
    }

    var isVertical: Bool { return bits & 1 == 1 }
    var identifier: any AlignmentID.Type { return AlignmentKey.known[Int(bits / 2)] }
    /// Whether it is an edge or the middle, for which nobody asks the views inside.
    var isOwn: Bool { return identifier is any OwnLine.Type }

    public static func < (first: AlignmentKey, second: AlignmentKey) -> Bool { return first.bits < second.bits }
}

/// A view's size, and where its lines are.
public struct ViewDimensions {
    let size: CGSize
    var guide: (AlignmentKey, CGSize) -> CGFloat? = { _, _ in nil }

    public var width: CGFloat { return size.width }
    public var height: CGFloat { return size.height }

    private func value(_ key: AlignmentKey) -> CGFloat {
        return guide(key, size) ?? key.identifier.defaultValue(in: self)
    }

    public subscript(guide: HorizontalAlignment) -> CGFloat { return value(guide.key) }
    public subscript(guide: VerticalAlignment) -> CGFloat { return value(guide.key) }
    public subscript(explicit guide: HorizontalAlignment) -> CGFloat? { return self.guide(guide.key, size) }
    public subscript(explicit guide: VerticalAlignment) -> CGFloat? { return self.guide(guide.key, size) }
}

extension ViewDimensions: Equatable {
    public static func == (first: ViewDimensions, second: ViewDimensions) -> Bool { return first.size == second.size }
}

/// The edges and the middle of a view: a container has its own, whatever the views in it say.
private protocol OwnLine: AlignmentID {}
extension OwnLine {
    static func _combineExplicit(childValue: CGFloat, _ number: Int, into parentValue: inout CGFloat?) {}
}

private enum Lines {
    enum Leading: OwnLine { static func defaultValue(in context: ViewDimensions) -> CGFloat { return 0 } }
    enum Center: OwnLine {
        static func defaultValue(in context: ViewDimensions) -> CGFloat { return context.width / 2 }
    }
    enum Trailing: OwnLine {
        static func defaultValue(in context: ViewDimensions) -> CGFloat { return context.width }
    }
    enum Top: OwnLine { static func defaultValue(in context: ViewDimensions) -> CGFloat { return 0 } }
    enum Middle: OwnLine {
        static func defaultValue(in context: ViewDimensions) -> CGFloat { return context.height / 2 }
    }
    enum Bottom: OwnLine {
        static func defaultValue(in context: ViewDimensions) -> CGFloat { return context.height }
    }
    enum FirstBaseline: AlignmentID {
        static func defaultValue(in context: ViewDimensions) -> CGFloat { return context.height }
        static func _combineExplicit(childValue: CGFloat, _ number: Int, into parentValue: inout CGFloat?) {
            parentValue = min(parentValue ?? childValue, childValue)
        }
    }
    enum LastBaseline: AlignmentID {
        static func defaultValue(in context: ViewDimensions) -> CGFloat { return context.height }
        static func _combineExplicit(childValue: CGFloat, _ number: Int, into parentValue: inout CGFloat?) {
            parentValue = max(parentValue ?? childValue, childValue)
        }
    }
    enum SeparatorLeading: AlignmentID {
        static func defaultValue(in context: ViewDimensions) -> CGFloat { return 0 }
        static func _combineExplicit(childValue: CGFloat, _ number: Int, into parentValue: inout CGFloat?) {
            parentValue = min(parentValue ?? childValue, childValue)
        }
    }
    enum SeparatorTrailing: AlignmentID {
        static func defaultValue(in context: ViewDimensions) -> CGFloat { return context.width }
        static func _combineExplicit(childValue: CGFloat, _ number: Int, into parentValue: inout CGFloat?) {
            parentValue = max(parentValue ?? childValue, childValue)
        }
    }
}

@frozen
public struct HorizontalAlignment: Equatable {
    public let key: AlignmentKey

    public init(_ identifier: any AlignmentID.Type) { key = AlignmentKey(identifier, isVertical: false) }
    init(key: AlignmentKey) { self.key = key }

    public static let leading = HorizontalAlignment(Lines.Leading.self)
    public static let center = HorizontalAlignment(Lines.Center.self)
    public static let trailing = HorizontalAlignment(Lines.Trailing.self)
    public static let listRowSeparatorLeading = HorizontalAlignment(Lines.SeparatorLeading.self)
    public static let listRowSeparatorTrailing = HorizontalAlignment(Lines.SeparatorTrailing.self)

    public func combineExplicit<Values: Sequence>(_ values: Values) -> CGFloat? where Values.Element == CGFloat? {
        return combinedGuide(key, values.compactMap { $0 })
    }
}

@frozen
public struct VerticalAlignment: Equatable {
    public let key: AlignmentKey

    public init(_ identifier: any AlignmentID.Type) { key = AlignmentKey(identifier, isVertical: true) }
    init(key: AlignmentKey) { self.key = key }

    public static let top = VerticalAlignment(Lines.Top.self)
    public static let center = VerticalAlignment(Lines.Middle.self)
    public static let bottom = VerticalAlignment(Lines.Bottom.self)
    public static let firstTextBaseline = VerticalAlignment(Lines.FirstBaseline.self)
    public static let lastTextBaseline = VerticalAlignment(Lines.LastBaseline.self)

    public func combineExplicit<Values: Sequence>(_ values: Values) -> CGFloat? where Values.Element == CGFloat? {
        return combinedGuide(key, values.compactMap { $0 })
    }
}

@frozen
public struct Alignment: Equatable {
    public var horizontal: HorizontalAlignment
    public var vertical: VerticalAlignment

    @inlinable
    public init(horizontal: HorizontalAlignment, vertical: VerticalAlignment) {
        self.horizontal = horizontal
        self.vertical = vertical
    }

    public static let center = Alignment(horizontal: .center, vertical: .center)
    public static let leading = Alignment(horizontal: .leading, vertical: .center)
    public static let trailing = Alignment(horizontal: .trailing, vertical: .center)
    public static let top = Alignment(horizontal: .center, vertical: .top)
    public static let bottom = Alignment(horizontal: .center, vertical: .bottom)
    public static let topLeading = Alignment(horizontal: .leading, vertical: .top)
    public static let topTrailing = Alignment(horizontal: .trailing, vertical: .top)
    public static let bottomLeading = Alignment(horizontal: .leading, vertical: .bottom)
    public static let bottomTrailing = Alignment(horizontal: .trailing, vertical: .bottom)
    public static let centerFirstTextBaseline = Alignment(horizontal: .center, vertical: .firstTextBaseline)
    public static let centerLastTextBaseline = Alignment(horizontal: .center, vertical: .lastTextBaseline)
    public static let leadingFirstTextBaseline = Alignment(horizontal: .leading, vertical: .firstTextBaseline)
    public static let leadingLastTextBaseline = Alignment(horizontal: .leading, vertical: .lastTextBaseline)
    public static let trailingFirstTextBaseline = Alignment(horizontal: .trailing, vertical: .firstTextBaseline)
    public static let trailingLastTextBaseline = Alignment(horizontal: .trailing, vertical: .lastTextBaseline)
}

@frozen
nonisolated public struct _AlignmentWritingModifier: ViewModifier {
    public let key: AlignmentKey
    @usableFromInline
    @preconcurrency
    internal let computeValue: @Sendable (ViewDimensions) -> CGFloat
    public typealias Body = Never

    @preconcurrency
    @inlinable
    nonisolated internal init(key: AlignmentKey, computeValue: @escaping @Sendable (ViewDimensions) -> CGFloat) {
        self.key = key
        self.computeValue = computeValue
    }

    public static func _makeView(
        modifier: _GraphValue<_AlignmentWritingModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (key, compute) = (modifier.value.key, modifier.value.computeValue)
        return body(_Graph(), inputs).changing { item in
            var changed = item
            changed.guide = { asked, size in
                guard asked == key else { return item.guide(asked, size) }
                return compute(ViewDimensions(size: size, guide: item.guide))
            }
            return changed
        }
    }
}

extension View {
    @preconcurrency
    @inlinable
    nonisolated public func alignmentGuide(
        _ guide: HorizontalAlignment, computeValue: @escaping @Sendable (ViewDimensions) -> CGFloat
    ) -> some View { return modifier(_AlignmentWritingModifier(key: guide.key, computeValue: computeValue)) }
    @preconcurrency
    @inlinable
    nonisolated public func alignmentGuide(
        _ guide: VerticalAlignment, computeValue: @escaping @Sendable (ViewDimensions) -> CGFloat
    ) -> some View { return modifier(_AlignmentWritingModifier(key: guide.key, computeValue: computeValue)) }
}
