// Reports the position and state of each contact in a gesture.
//
// Used by views that track several touches at once.
// Uses the UIKit touches routed by touch delivery and the view's coordinate spaces.
//
// Main parts, in order: contacts, collection, and gesture.

import CoreGraphics
import Foundation

public struct SpatialEventCollection: Collection, Equatable {
    public struct Event: Identifiable, Hashable {
        public struct ID: Hashable {
            let number: ObjectIdentifier
            public static func == (a: ID, b: ID) -> Bool { return a.number == b.number }
            public func hash(into hasher: inout Hasher) { hasher.combine(number) }
            public var hashValue: Int { return hashed(self) }
        }

        public enum Kind: Hashable {
            case touch, directPinch, indirectPinch, pencil, pointer

            private var number: Int {
                switch self {
                case .touch: return 0
                case .directPinch: return 1
                case .indirectPinch: return 2
                case .pencil: return 3
                case .pointer: return 4
                }
            }

            public static func == (a: Kind, b: Kind) -> Bool { return a.number == b.number }
            public func hash(into hasher: inout Hasher) { hasher.combine(number) }
            public var hashValue: Int { return hashed(self) }
        }

        public enum Phase: Hashable {
            case active, ended, cancelled

            private var number: Int {
                switch self {
                case .active: return 0
                case .ended: return 1
                case .cancelled: return 2
                }
            }

            public static func == (a: Phase, b: Phase) -> Bool { return a.number == b.number }
            public func hash(into hasher: inout Hasher) { hasher.combine(number) }
            public var hashValue: Int { return hashed(self) }
        }

        public struct InputDevicePose: Hashable {
            public var altitude: Angle
            public var azimuth: Angle

            public static func == (a: InputDevicePose, b: InputDevicePose) -> Bool {
                return a.altitude == b.altitude && a.azimuth == b.azimuth
            }

            public func hash(into hasher: inout Hasher) {
                hasher.combine(altitude.radians)
                hasher.combine(azimuth.radians)
            }

            public var hashValue: Int { return hashed(self) }
        }

        public var id: ID
        public var timestamp: TimeInterval
        public var kind: Kind
        public var location: CGPoint
        public var phase: Phase
        public var modifierKeys: EventModifiers
        public var inputDevicePose: InputDevicePose?

        public func hash(into hasher: inout Hasher) {
            hasher.combine(id)
            hasher.combine(timestamp)
            hasher.combine(kind)
            hasher.combine(location.x)
            hasher.combine(location.y)
            hasher.combine(phase)
            hasher.combine(modifierKeys.rawValue)
            hasher.combine(inputDevicePose)
        }

        public static func == (a: Event, b: Event) -> Bool {
            return a.id == b.id && a.timestamp == b.timestamp && a.kind == b.kind && a.location == b.location
                && a.phase == b.phase && a.modifierKeys.rawValue == b.modifierKeys.rawValue
                && a.inputDevicePose == b.inputDevicePose
        }

        public var hashValue: Int { return hashed(self) }
    }

    public struct Index: Comparable {
        let offset: Int
        public static func < (lhs: Index, rhs: Index) -> Bool { return lhs.offset < rhs.offset }
        public static func == (a: Index, b: Index) -> Bool { return a.offset == b.offset }
    }

    public struct Iterator: IteratorProtocol {
        var remaining: IndexingIterator<[Event]>
        public mutating func next() -> Event? { return remaining.next() }
    }

    let events: [Event]

    public static func == (lhs: SpatialEventCollection, rhs: SpatialEventCollection) -> Bool {
        return lhs.events == rhs.events
    }

    public var startIndex: Index { return Index(offset: 0) }
    public var endIndex: Index { return Index(offset: events.count) }
    public subscript(position: Index) -> Event { return events[position.offset] }
    public subscript(index: Event.ID) -> Event? { return events.first { $0.id == index } }
    public func index(after index: Index) -> Index { return Index(offset: index.offset + 1) }
    public func makeIterator() -> Iterator { return Iterator(remaining: events.makeIterator()) }
}

nonisolated public struct SpatialEventGesture: Gesture {
    public typealias Value = SpatialEventCollection
    public typealias Body = Never
    public let coordinateSpace: CoordinateSpace

    public init(coordinateSpace: any CoordinateSpaceProtocol = .local) {
        self.coordinateSpace = coordinateSpace.coordinateSpace
    }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        let space = gesture.value.coordinateSpace
        return _GestureOutputs { sample in
            guard sample.phase != .clock, !sample.contacts.isEmpty else { return .waiting }
            let events = sample.contacts.map { contact in
                var adjusted = contact
                adjusted.location = inputs.location(contact.location, space)
                return adjusted
            }
            let value = SpatialEventCollection(events: events)
            return events.contains { $0.phase == .active } ? .changed(value) : .ended(value)
        }
    }
}
