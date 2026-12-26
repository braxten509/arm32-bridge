// Describes hardware features and regions reserved by the system.
//
// Used by views that lay out around the phone's screen features.
// Uses geometry values and the current environment.
//
// Main parts, in order: hinge status and reserved regions.

import CoreGraphics

public struct DeviceHinge: Hashable, Sendable {
    public struct Status: Hashable, Sendable {
        private let value: Int
        public static var closed: Self { return Self(value: 0) }
        public static var partiallyOpen: Self { return Self(value: 1) }
        public static var fullyOpen: Self { return Self(value: 2) }
    }

    public var status: Status
    public var angle: Angle

    public static func == (first: Self, second: Self) -> Bool {
        return first.status == second.status && first.angle.radians == second.angle.radians
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(status)
        hasher.combine(angle.radians)
    }
}

public struct DeviceHingeContext: Equatable, Sendable {
    public var hinge: DeviceHinge?
}

public struct ReservedRegion: Hashable, Identifiable, Sendable {
    public struct ID: Hashable, Sendable, CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
        let name: String
        public var description: String { return name }
        public var debugDescription: String { return "ReservedRegion.ID(\(name))" }
        public var customMirror: Mirror { return Mirror(self, children: ["name": name]) }
    }

    public struct Kind: Hashable, Sendable, CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
        private let name: String
        public static var occlusion: Self { return Self(name: "occlusion") }
        public static var division: Self { return Self(name: "division") }
        public var description: String { return name }
        public var debugDescription: String { return "ReservedRegion.Kind.\(name)" }
        public var customMirror: Mirror { return Mirror(self, children: ["name": name]) }
    }

    @frozen
    public struct QueryOptions: OptionSet, Hashable, Sendable {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }
        public static var includeInactive: Self { return Self(rawValue: 1) }
    }

    private let identifier: ID
    private let regionKind: Kind
    private let rectangle: CGRect
    private let insets: EdgeInsets
    private let active: Bool

    public var id: ID { return identifier }
    public var kind: Kind { return regionKind }
    public var frame: CGRect { return rectangle }
    public var margins: EdgeInsets { return insets }
    public var isActive: Bool { return active }

    public static func == (first: Self, second: Self) -> Bool {
        return first.id == second.id && first.kind == second.kind && first.frame == second.frame
            && first.margins == second.margins && first.isActive == second.isActive
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(id)
        hasher.combine(kind)
        hasher.combine(frame.origin.x)
        hasher.combine(frame.origin.y)
        hasher.combine(frame.size.width)
        hasher.combine(frame.size.height)
        hasher.combine(margins.top)
        hasher.combine(margins.leading)
        hasher.combine(margins.bottom)
        hasher.combine(margins.trailing)
        hasher.combine(isActive)
    }
}

extension ReservedRegion: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { return "\(kind) at \(frame)" }
    public var debugDescription: String { return "ReservedRegion(id: \(id), kind: \(kind), frame: \(frame))" }
    public var customMirror: Mirror {
        return Mirror(
            self,
            children: [
                "id": id, "kind": kind, "frame": frame, "margins": margins, "isActive": isActive,
            ] as KeyValuePairs<String, Any>)
    }
}
