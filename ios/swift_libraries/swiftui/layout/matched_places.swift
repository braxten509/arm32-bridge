// Shares the place of one view with another, even across changes to the tree.
//
// Used by matched geometry and navigation transition sources.
// Uses Spot, the layout pass, and the same moving values as other effects.
//
// Main parts, in order: namespace identities, matched places, and transition source settings.

import CoreGraphics
import Foundation

@frozen @propertyWrapper
public struct Namespace: DynamicProperty, ConnectedProperty, Sendable {
    @frozen
    public struct ID: Hashable, Sendable {
        package var id: Int
    }

    private static var lastID = 0
    @usableFromInline
    internal var id: Int

    @inlinable public init() { id = 0 }

    public var wrappedValue: ID { return ID(id: id) }

    mutating func connect(_ node: Node, _ place: Int) {
        if let kept = node.kept[place] as? ID {
            id = kept.id
        } else {
            Namespace.lastID += 1
            id = Namespace.lastID
            node.kept[place] = wrappedValue
        }
    }
}

@frozen
public struct MatchedGeometryProperties: OptionSet, Sendable {
    public let rawValue: UInt32
    @inlinable public init(rawValue: UInt32) { self.rawValue = rawValue }
    public static let position = Self(rawValue: 1)
    public static let size = Self(rawValue: 2)
    public static let frame: Self = [.position, .size]
}

struct MatchedPlaceKey: Hashable {
    let namespace: Namespace.ID
    let id: AnyHashable
}

private final class MatchedPlaces {
    var entries: [MatchedPlaceKey: PlaceEntry] = [:]
}

private final class PlaceEntry {
    var source: Int?
    var frame: CGRect?
    var participants: Set<Int> = []
    var movement: Movement<CGRect.AnimatableData>?

    func show(_ frame: CGRect, inputs: _ViewInputs, transaction: Transaction) -> CGRect {
        let moving = movement ?? Movement(frame.animatableData)
        movement = moving
        moving.go(to: frame.animatableData, transaction, inputs.environment, at: inputs.node.updates.now)
        var picture = frame
        picture.animatableData = moving.value(at: inputs.node.updates.now)
        if moving.isMoving { inputs.node.updates.keepMoving() }
        return picture
    }
}

private final class PlacedMatch {
    let spot = Spot()
    var frame: CGRect?
    var transaction = Transaction()
    var round = -1
    var key: MatchedPlaceKey?
}

nonisolated struct MatchGeometry: ViewModifier {
    let key: MatchedPlaceKey
    let properties: MatchedGeometryProperties
    let anchor: UnitPoint
    let isSource: Bool
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let node = inputs.node
        let updates = node.updates
        var root = node
        while let parent = root.parent { root = parent }
        let places = root.kept["matched places"] as? MatchedPlaces ?? MatchedPlaces()
        root.kept["matched places"] = places
        let record = node.kept["matched place"] as? PlacedMatch ?? PlacedMatch()
        let number = node.number
        if record.key != value.key {
            if let old = record.key { remove(number, from: old, in: places) }
            record.key = value.key
        }
        if node.kept["matched place"] == nil {
            node.kept["matched place"] = record
            node.atEnd {
                if let key = record.key { remove(number, from: key, in: places) }
            }
        }
        if record.round != updates.round {
            record.round = updates.round
            record.transaction = inputs.transaction
        }
        let entry = places.entries[value.key] ?? PlaceEntry()
        places.entries[value.key] = entry
        entry.participants.insert(number)
        if value.isSource { entry.source = number }
        if !value.isSource, entry.source == number { entry.source = nil }

        return body(_Graph(), inputs).gathering { items in
            guard !items.isEmpty else { return [] }
            let item = items.count == 1 ? items[0] : layered(items, .center)
            return [
                item.placed { whole, look, host, place in
                    record.spot.note(whole.rectangle, look, host)
                    let local = CGRect(origin: .zero, size: whole.rectangle.size)
                    let natural = record.spot.onScreen(local)
                    let isSource = entry.source == number && value.isSource
                    if isSource, entry.frame != natural {
                        entry.frame = natural
                        updates.arrangeAgain()
                    }
                    guard let match = entry.frame else {
                        place(whole, look, host)
                        return
                    }
                    let picture = entry.show(match, inputs: inputs, transaction: record.transaction)
                    let inside = record.spot.inside(picture)
                    let size = value.properties.contains(.size) ? inside.size : local.size
                    let targetX = inside.left + inside.size.width * value.anchor.x
                    let targetY = inside.top + inside.size.height * value.anchor.y
                    let position =
                        value.properties.contains(.position)
                        ? CGPoint(x: targetX - size.width * value.anchor.x, y: targetY - size.height * value.anchor.y)
                        : CGPoint.zero
                    let rectangle = CGRect(
                        whole.rectangle.left + (look.isMirrored ? -position.x : position.x),
                        whole.rectangle.top + position.y, size.width, size.height)
                    place(Place(rectangle, ProposedViewSize(size)), look, host)
                }
            ]
        }
    }

    private static func remove(_ number: Int, from key: MatchedPlaceKey, in places: MatchedPlaces) {
        guard let entry = places.entries[key] else { return }
        entry.participants.remove(number)
        if entry.source == number { entry.source = nil }
        if entry.participants.isEmpty {
            entry.movement?.finish()
            places.entries[key] = nil
        }
    }
}

@frozen
nonisolated public struct _MatchedGeometryEffect<ID: Hashable>: ViewModifier {
    public var id: ID
    public var namespace: Namespace.ID
    public var args: (properties: MatchedGeometryProperties, anchor: UnitPoint, isSource: Bool)
    public typealias Body = Never

    @inlinable
    nonisolated public init(
        id: ID, namespace: Namespace.ID, properties: MatchedGeometryProperties, anchor: UnitPoint, isSource: Bool
    ) {
        (self.id, self.namespace) = (id, namespace)
        args = (properties: properties, anchor: anchor, isSource: isSource)
    }

    public static func _makeView(
        modifier: _GraphValue<_MatchedGeometryEffect<ID>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let effect = modifier.value
        let match = MatchGeometry(
            key: MatchedPlaceKey(namespace: effect.namespace, id: AnyHashable(effect.id)),
            properties: effect.args.properties, anchor: effect.args.anchor, isSource: effect.args.isSource)
        return MatchGeometry._makeView(modifier: _GraphValue(match), inputs: inputs, body: body)
    }
}

extension View {
    nonisolated public func matchedGeometryEffect<ID: Hashable>(
        id: ID, in namespace: Namespace.ID, properties: MatchedGeometryProperties = .frame,
        anchor: UnitPoint = .center, isSource: Bool = true
    ) -> some View {
        let key = MatchedPlaceKey(namespace: namespace, id: AnyHashable(id))
        return modifier(MatchGeometry(key: key, properties: properties, anchor: anchor, isSource: isSource))
    }
}

public protocol MatchedTransitionSourceConfiguration: Sendable {
    func _update(configuration: inout _ResolvedMatchedTransitionSourceConfiguration)
}

/// What programs hand on between configurations; the styles themselves are read from the configuration.
public struct _ResolvedMatchedTransitionSourceConfiguration: Sendable {}

public struct EmptyMatchedTransitionSourceConfiguration: MatchedTransitionSourceConfiguration {
    public func _update(configuration: inout _ResolvedMatchedTransitionSourceConfiguration) {}
}

private struct StyledTransitionSource: MatchedTransitionSourceConfiguration, @unchecked Sendable {
    let prior: any MatchedTransitionSourceConfiguration
    var background: Color?
    var clippingSize: CGSize?
    var shadow: (color: Color, radius: CGFloat, x: CGFloat, y: CGFloat)?
}

extension MatchedTransitionSourceConfiguration {
    public func _update(configuration: inout _ResolvedMatchedTransitionSourceConfiguration) {}

    public func clipShape(_ shape: RoundedRectangle) -> some MatchedTransitionSourceConfiguration {
        return StyledTransitionSource(prior: self, clippingSize: shape.cornerSize)
    }

    public func background(_ style: Color) -> some MatchedTransitionSourceConfiguration {
        return StyledTransitionSource(prior: self, background: style)
    }

    public func shadow(
        color: Color = Color(.sRGBLinear, white: 0, opacity: 0.33), radius: CGFloat, x: CGFloat = 0, y: CGFloat = 0
    ) -> some MatchedTransitionSourceConfiguration {
        return StyledTransitionSource(prior: self, shadow: (color, radius, x, y))
    }
}

struct TransitionSource {
    let key: MatchedPlaceKey
    let configuration: any MatchedTransitionSourceConfiguration
    let spot: Spot
}

private nonisolated struct MarksTransitionSource: ViewModifier {
    let key: MatchedPlaceKey
    let configuration: any MatchedTransitionSourceConfiguration
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return body(_Graph(), inputs).changing { item in
            let source = TransitionSource(
                key: modifier.value.key, configuration: modifier.value.configuration,
                spot: Spot())
            inputs.node.kept["transition source"] = source
            return item.placed { whole, look, host, place in
                source.spot.note(whole.rectangle, look, host)
                place(whole, look, host)
            }
        }
    }
}

extension View {
    nonisolated public func matchedTransitionSource(id: some Hashable, in namespace: Namespace.ID) -> some View {
        return matchedTransitionSource(id: id, in: namespace) { $0 }
    }

    nonisolated public func matchedTransitionSource(
        id: some Hashable, in namespace: Namespace.ID,
        configuration: (EmptyMatchedTransitionSourceConfiguration) -> some MatchedTransitionSourceConfiguration
    ) -> some View {
        return modifier(
            MarksTransitionSource(
                key: MatchedPlaceKey(namespace: namespace, id: AnyHashable(id)),
                configuration: configuration(EmptyMatchedTransitionSourceConfiguration())))
    }
}
