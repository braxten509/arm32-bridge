// Names the properties that a view can carry to another place.
//
// Used by detached views and preference readers.
// Uses one bit for each property.
//
// Main parts, in order: properties, preference matching, and the empty selection.

public struct _DetachableProperties: OptionSet, Sendable {
    public let rawValue: UInt32

    public init(rawValue: UInt32) { self.rawValue = rawValue }

    public static let position = Self(rawValue: 1 << 0)
    public static let dimensions = Self(rawValue: 1 << 1)
    public static let environment = Self(rawValue: 1 << 2)
    public static let transaction = Self(rawValue: 1 << 3)
    public static let layout = Self(rawValue: 1 << 4)
    public static let all: Self = [.position, .dimensions, .environment, .transaction, .layout]
}

public protocol _Detachable {
    static func matches<Key: PreferenceKey>(key: Key.Type) -> Bool
    static var detachedProperties: _DetachableProperties { get }
}

extension _Detachable {
    public static var detachedProperties: _DetachableProperties { return .all }
}

public struct _DetachedKey<Key: PreferenceKey>: _Detachable {
    public static func matches<Asked: PreferenceKey>(key: Asked.Type) -> Bool {
        return ObjectIdentifier(key) == ObjectIdentifier(Key.self)
    }
}

public struct _EmptyDetached: _Detachable {
    public static var detachedProperties: _DetachableProperties { return [] }
    public static func matches<Key: PreferenceKey>(key: Key.Type) -> Bool { return false }
}
