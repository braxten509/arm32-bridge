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

/// How the parts now being placed are to look.
struct Look {
    var opacity: Double = 1
    var isTouchable = true
    var touchShape: ((CGPoint, CGRect) -> Bool)?
    /// Turns, stretches and the like, from place to place in the view that holds the parts.
    var transform = CATransform3DIdentity
    /// Whether the parts are laid out from right to left, as Arabic is.
    private(set) var isMirrored = false
    /// How far to the side they lie, or for mirrored ones where both sides' distances meet.
    private var side: CGFloat = 0
    /// The room around that nothing covers, and all there is.
    var room: SafeRoom?

    /// Where a rectangle of the layout really lies.
    func real(_ rectangle: CGRect) -> CGRect {
        let left = isMirrored ? side - rectangle.right : rectangle.left + side
        return CGRect(left, rectangle.top, rectangle.size.width, rectangle.size.height)
    }

    /// The other way round: a real rectangle as the layout sees it.
    func laidOut(_ real: CGRect) -> CGRect {
        let left = isMirrored ? side - real.right : real.left - side
        return CGRect(left, real.top, real.size.width, real.size.height)
    }

    /// The same for what is inside of `rectangle`, which stays where it is but is laid out in `direction`.
    func turned(_ direction: LayoutDirection, in rectangle: CGRect) -> Look {
        guard (direction == .rightToLeft) != isMirrored else { return self }
        let place = real(rectangle)
        var turned = self
        turned.isMirrored = !isMirrored
        turned.side = turned.isMirrored ? place.left + rectangle.right : place.left - rectangle.left
        turned.room = room?.mirrored(in: rectangle)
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
    /// What the program itself and lists of data call it, the innermost first.
    var identities: [AnyHashable] = []
    /// The section it belongs to, if it is in one.
    var section: SectionPlace?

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
        // Only the view itself matters more or less, not what a frame or room around it makes of it.
        changed.traits[ObjectIdentifier(LayoutPriorityTraitKey.self)] = nil
        changed.spacing = spacing
        changed.isLeaving = isLeaving
        changed.identities = identities
        changed.section = section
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
    guard !key.isOwn else { return nil }
    var combined: CGFloat?
    for (number, value) in values.enumerated() {
        key.identifier._combineExplicit(childValue: value, number, into: &combined)
    }
    return combined
}

/// The size of `items` on top of each other: that of those that matter most.
private func layersSize(_ items: [Item], _ alignment: Alignment, _ offer: ProposedViewSize) -> CGSize {
    let priorities = items.map { $0.trait(LayoutPriorityTraitKey.self) }
    let highest = priorities.max() ?? 0
    let first = zip(items, priorities).filter { $1 == highest }.map { $0.0 }
    return stacked(first.map { $0.dimensions(offer) }, alignment).size
}

/// Where views on top of each other lie when their guides meet, and how large they are together.
private func stacked(_ all: [ViewDimensions], _ alignment: Alignment) -> (corners: [CGPoint], size: CGSize) {
    let left = all.map { $0[alignment.horizontal] }.max() ?? 0
    let above = all.map { $0[alignment.vertical] }.max() ?? 0
    let corners = all.map { CGPoint(x: left - $0[alignment.horizontal], y: above - $0[alignment.vertical]) }
    let ends = zip(corners, all).map { ($0.x + $1.width, $0.y + $1.height) }
    return (corners, CGSize(width: ends.map { $0.0 }.max() ?? 0, height: ends.map { $0.1 }.max() ?? 0))
}

/// The places of `items` on top of each other, each offered the size of them all, and that size.
func layers(
    _ items: [Item], _ alignment: Alignment, _ offer: ProposedViewSize
) -> (places: [Place], size: CGSize) {
    let size = layersSize(items, alignment, offer)
    return (layerPlaces(items, alignment, size), size)
}

func layerPlaces(_ items: [Item], _ alignment: Alignment, _ size: CGSize) -> [Place] {
    let offer = ProposedViewSize(size)
    let priorities = items.map { $0.trait(LayoutPriorityTraitKey.self) }
    let highest = priorities.max() ?? 0
    let all = items.map { $0.dimensions(offer) }
    let first = zip(all, priorities).filter { $1 == highest }.map { $0.0 }
    let left = first.map { $0[alignment.horizontal] }.max() ?? 0
    let above = first.map { $0[alignment.vertical] }.max() ?? 0
    return all.map { dimensions in
        let corner = CGPoint(x: left - dimensions[alignment.horizontal], y: above - dimensions[alignment.vertical])
        return Place(CGRect(origin: corner, size: dimensions.size), offer)
    }
}

/// Parts on top of each other.
func layered(_ items: [Item], _ alignment: Alignment) -> Item {
    if items.count == 1, !items[0].isLeaving {
        var item = items[0]
        item.guide = { [guide = item.guide] key, size in key.isOwn ? nil : guide(key, size) }
        return item
    }
    let staying = items.filter { !$0.isLeaving }
    var item = Item(size: { layersSize(staying, alignment, $0) }) { whole, look, host in
        var next = layerPlaces(staying, alignment, whole.rectangle.size).makeIterator()
        let corner = whole.rectangle.origin
        let places = items.map { $0.isLeaving ? .nowhere : (next.next() ?? .nowhere).moved(corner.x, corner.y) }
        placeAll(items, places, look, host)
    }
    item.guide = { key, size in innerGuide(key, staying, layerPlaces(staying, alignment, size)) }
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

/// Where a part goes in the middle of a rectangle, whatever its guides say.
func centered(_ item: Item, _ offer: ProposedViewSize, in rectangle: CGRect) -> Place {
    let own = item.size(offer)
    let corner = CGPoint(
        x: rectangle.left + (rectangle.size.width - own.width) / 2,
        y: rectangle.top + (rectangle.size.height - own.height) / 2)
    return Place(CGRect(origin: corner, size: own), offer)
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
