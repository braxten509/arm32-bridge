// Gives every part of a screen its size and place, the way SwiftUI does.
//
// A part is offered a size, answers with the one it takes, and is then put somewhere.
//
// Used by `views.swift`, `modifiers.swift` and `platform_views.swift`, which make the items, and by
// `parts_view.swift`, which shows them.
//
// Main parts, in order: the values programs use, `Item`, layers of items, frames, and the
// smallest helpers for changing an item.

import CoreGraphics
import UIKit

@frozen
public struct ProposedViewSize: Equatable {
    public var width: CGFloat?
    public var height: CGFloat?

    public static let zero = ProposedViewSize(width: 0, height: 0)
    public static let unspecified = ProposedViewSize(width: nil, height: nil)
    public static let infinity = ProposedViewSize(width: .infinity, height: .infinity)

    @inlinable
    public init(width: CGFloat?, height: CGFloat?) { (self.width, self.height) = (width, height) }

    @inlinable
    public init(_ size: CGSize) { self.init(width: size.width, height: size.height) }

    @inlinable
    public func replacingUnspecifiedDimensions(by size: CGSize = CGSize(width: 10, height: 10)) -> CGSize {
        return CGSize(width: width ?? size.width, height: height ?? size.height)
    }
}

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
public struct SafeAreaRegions: OptionSet {
    public let rawValue: UInt
    @inlinable
    public init(rawValue: UInt) { self.rawValue = rawValue }

    public static let container = SafeAreaRegions(rawValue: 1)
    public static let keyboard = SafeAreaRegions(rawValue: 2)
    public static let all = SafeAreaRegions(rawValue: .max)
}

/// How the parts now being placed are to look.
struct Look {
    var opacity: Double = 1
    var isTouchable = true
    /// Turns, stretches and the like, from place to place in the view that holds the parts.
    var transform = CATransform3DIdentity
    /// Whether the parts are laid out from right to left, as Arabic is.
    private(set) var isMirrored = false
    /// How far to the side they lie, or for mirrored ones where both sides' distances meet.
    private var side: CGFloat = 0

    /// Where a rectangle of the layout really lies.
    func real(_ rectangle: CGRect) -> CGRect {
        let left = isMirrored ? side - rectangle.right : rectangle.left + side
        return CGRect(left, rectangle.top, rectangle.size.width, rectangle.size.height)
    }

    /// The same for what is inside of `rectangle`, which stays where it is but is laid out in `direction`.
    func turned(_ direction: LayoutDirection, in rectangle: CGRect) -> Look {
        guard (direction == .rightToLeft) != isMirrored else { return self }
        let place = real(rectangle)
        var turned = self
        turned.isMirrored = !isMirrored
        turned.side = turned.isMirrored ? place.left + rectangle.right : place.left - rectangle.left
        return turned
    }
}

/// Where a part goes, and the room it was offered when it chose its size.
struct Place {
    var rectangle: CGRect
    var offer: ProposedViewSize

    init(_ rectangle: CGRect, _ offer: ProposedViewSize? = nil) {
        self.rectangle = rectangle
        self.offer = offer ?? ProposedViewSize(rectangle.size)
    }

    static let nowhere = Place(.zero)

    func moved(_ x: CGFloat, _ y: CGFloat) -> Place { return Place(rectangle.moved(x, y), offer) }
}

/// Sizes already asked for in this layout, as each view above asks several times.
private final class KnownSizes {
    private var sizes: [(offer: ProposedViewSize, size: CGSize)] = []

    func size(_ offer: ProposedViewSize, _ ask: (ProposedViewSize) -> CGSize) -> CGSize {
        if let known = sizes.first(where: { $0.offer == offer }) { return known.size }
        let size = ask(offer)
        sizes.append((offer, size))
        return size
    }
}

/// One part of the screen, as big as it wants to be for the room it is offered.
struct Item {
    typealias Placing = (Place, Look, PartsView) -> Void

    private let knownSizes = KnownSizes()
    private let askedSize: (ProposedViewSize) -> CGSize
    var place: Placing
    /// What the view says about itself to those around it: its height above others and the like.
    var traits: [ObjectIdentifier: Any] = [:]
    /// Where a line for aligning lies, if the view or one in it says so itself.
    var guide: (AlignmentKey, CGSize) -> CGFloat? = { _, _ in nil }
    var spacing = ViewSpacing()
    /// Set while it is on its way out: it takes no more room, and stays where it was.
    var isLeaving = false
    /// What a list of data calls it, or the program itself.
    var identity: AnyHashable?

    init(size: @escaping (ProposedViewSize) -> CGSize, place: @escaping Placing) {
        askedSize = size
        self.place = place
    }

    func size(_ offer: ProposedViewSize) -> CGSize { return knownSizes.size(offer, askedSize) }

    func dimensions(_ offer: ProposedViewSize) -> ViewDimensions {
        return ViewDimensions(size: size(offer), guide: guide)
    }

    func trait<Key: _ViewTraitKey>(_ key: Key.Type) -> Key.Value {
        return (traits[ObjectIdentifier(key)] as? Kept<Key.Value>)?.value ?? Key.defaultValue
    }

    /// A part that takes all it is offered, or `least` when it may choose.
    static func filling(_ view: UIView, _ inputs: _ViewInputs, least: CGFloat = 10) -> Item {
        return showing(view, inputs) { $0.replacingUnspecifiedDimensions(by: CGSize(width: least, height: least)) }
    }

    /// A part shown by one of UIKit's views.
    static func showing(
        _ view: UIView, _ inputs: _ViewInputs, size: @escaping (ProposedViewSize) -> CGSize
    ) -> Item {
        return Item(size: size) { place, look, host in host.show(view, place.rectangle, look, inputs) }
    }

    /// The same part, offered and given other sizes and places.
    func changed(
        size: @escaping (ProposedViewSize, Item) -> CGSize, place: @escaping (Place, Item) -> Place
    ) -> Item {
        var changed = Item(size: { size($0, self) }) { whole, look, host in
            self.place(place(whole, self), look, host)
        }
        changed.traits = traits
        changed.spacing = spacing
        changed.isLeaving = isLeaving
        changed.identity = identity
        changed.guide = { key, size in
            let inside = place(Place(CGRect(origin: .zero, size: size)), self).rectangle
            return self.guide(key, inside.size).map { $0 + (key.isVertical ? inside.origin.y : inside.origin.x) }
        }
        return changed
    }

    /// The same part with something done around its placing.
    func placed(_ place: @escaping (Place, Look, PartsView, Placing) -> Void) -> Item {
        var changed = self
        changed.place = { whole, look, host in place(whole, look, host, self.place) }
        return changed
    }

    func looking(_ change: @escaping (inout Look, CGRect) -> Void) -> Item {
        return placed { whole, look, host, place in
            var look = look
            change(&look, whole.rectangle)
            place(whole, look, host)
        }
    }
}

/// Where each of several guides in one view puts the view's own.
func combinedGuide(_ key: AlignmentKey, _ values: [CGFloat]) -> CGFloat? {
    var combined: CGFloat?
    for (number, value) in values.enumerated() {
        key.identifier._combineExplicit(childValue: value, number, into: &combined)
    }
    return combined
}

/// The places of `items` on top of each other, their guides meeting, and the size of them all.
func layers(
    _ items: [Item], _ alignment: Alignment, _ offer: ProposedViewSize
) -> (places: [Place], size: CGSize) {
    let priorities = items.map { $0.trait(LayoutPriorityTraitKey.self) }
    let highest = priorities.max() ?? 0
    if priorities.contains(where: { $0 < highest }) {
        // The less important ones only fill the room of the others.
        let first = layers(items.filter { $0.trait(LayoutPriorityTraitKey.self) == highest }, alignment, offer)
        var known = first.places.makeIterator()
        let around = CGRect(origin: .zero, size: first.size)
        let places = zip(items, priorities).map { item, priority in
            priority == highest
                ? known.next() ?? .nowhere : aligned(item, ProposedViewSize(first.size), in: around, alignment)
        }
        return (places, first.size)
    }
    let all = items.map { $0.dimensions(offer) }
    let left = all.map { $0[alignment.horizontal] }.max() ?? 0
    let above = all.map { $0[alignment.vertical] }.max() ?? 0
    let places = all.map {
        Place(CGRect(left - $0[alignment.horizontal], above - $0[alignment.vertical], $0.width, $0.height), offer)
    }
    let width = places.map { $0.rectangle.right }.max() ?? 0
    let height = places.map { $0.rectangle.bottom }.max() ?? 0
    return (places, CGSize(width: width, height: height))
}

/// Parts on top of each other.
func layered(_ items: [Item], _ alignment: Alignment) -> Item {
    if items.count == 1, !items[0].isLeaving { return items[0] }
    let staying = items.filter { !$0.isLeaving }
    var item = Item(size: { layers(staying, alignment, $0).size }) { whole, look, host in
        var next = layers(staying, alignment, whole.offer).places.makeIterator()
        let corner = whole.rectangle.origin
        let places = items.map { $0.isLeaving ? .nowhere : (next.next() ?? .nowhere).moved(corner.x, corner.y) }
        placeAll(items, places, look, host)
    }
    item.guide = { key, size in innerGuide(key, staying, layers(staying, alignment, ProposedViewSize(size)).places) }
    item.spacing = staying.dropFirst().reduce(staying.first?.spacing ?? ViewSpacing()) { $0.union($1.spacing) }
    return item
}

/// Where a part goes in a rectangle, so that their guides meet.
func aligned(_ item: Item, _ offer: ProposedViewSize, in rectangle: CGRect, _ alignment: Alignment) -> Place {
    let own = item.dimensions(offer)
    let around = ViewDimensions(size: rectangle.size)
    let corner = CGPoint(
        x: rectangle.left + around[alignment.horizontal] - own[alignment.horizontal],
        y: rectangle.top + around[alignment.vertical] - own[alignment.vertical])
    return Place(CGRect(origin: corner, size: own.size), offer)
}

/// A frame that says how wide and high it is.
func framed(_ item: Item, width: CGFloat?, height: CGFloat?, _ alignment: Alignment) -> Item {
    func offer(_ offered: ProposedViewSize) -> ProposedViewSize {
        return ProposedViewSize(width: width ?? offered.width, height: height ?? offered.height)
    }
    return item.changed(
        size: { offered, item in
            if let width, let height { return CGSize(width: width, height: height) }
            let own = item.size(offer(offered))
            return CGSize(width: width ?? own.width, height: height ?? own.height)
        },
        place: { whole, item in aligned(item, offer(whole.offer), in: whole.rectangle, alignment)
        })
}

/// The smallest and largest a frame may be along one side.
struct Limits {
    var least: CGFloat?
    var ideal: CGFloat?
    var most: CGFloat?

    func clamped(_ value: CGFloat) -> CGFloat { return max(min(value, most ?? .infinity), least ?? 0) }

    func offer(_ offered: CGFloat?) -> CGFloat? {
        guard let offered else { return ideal.map { max($0, least ?? 0) } }
        return clamped(offered)
    }

    /// The frame's own length: the room offered within its limits, or the part's own.
    func length(_ offered: CGFloat?, _ own: CGFloat) -> CGFloat {
        guard let offered else { return ideal.map { max($0, least ?? 0) } ?? clamped(own) }
        let low = least ?? min(own, most ?? own)
        let high = most ?? max(own, least ?? own)
        return max(low, min(high, offered))
    }
}

func framed(_ item: Item, _ width: Limits, _ height: Limits, _ alignment: Alignment) -> Item {
    func offer(_ offered: ProposedViewSize) -> ProposedViewSize {
        return ProposedViewSize(width: width.offer(offered.width), height: height.offer(offered.height))
    }
    return item.changed(
        size: { offered, item in
            let own = item.size(offer(offered))
            return CGSize(
                width: width.length(offered.width, own.width), height: height.length(offered.height, own.height))
        },
        place: { whole, item in aligned(item, offer(whole.offer), in: whole.rectangle, alignment)
        })
}
