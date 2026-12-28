// The property wrapper for the fields of an entity that the system may read, sort and search by.
//
// Used by entities with `@Property`.
// Uses the value protocol and the display representations.
//
// Main parts, in order: the wrapper, and its saving.

import Foundation

@propertyWrapper
final public class EntityProperty<Value>: AnyIntentValue, @unchecked Sendable
where Value: _IntentValue, Value: Sendable {
    private var named: LocalizedStringResource?
    private var stored: Value?

    init(named: LocalizedStringResource?) { self.named = named }

    // Designated, as Apple's is: apps call the inner form of a designated initialiser too.
    public init() { named = nil }

    public convenience init(
        title: LocalizedStringResource? = nil, description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil
    ) {
        self.init(named: title)
    }

    final public var title: LocalizedStringResource {
        get { named ?? "" }
        set { named = newValue }
    }

    final public var isOptional: Bool { Value.self is any ExpressibleByNilLiteral.Type }

    final public var projectedValue: EntityProperty<Value> { self }

    final public var wrappedValue: Value {
        get {
            if let stored { return stored }
            if let type = Value.self as? any ExpressibleByNilLiteral.Type,
                let none = type.init(nilLiteral: ()) as? Value
            {
                return none
            }
            fatalError("The property \(String(localized: title)) was read before it was set")
        }
        set { stored = newValue }
    }
}

public struct EntityPropertyModifiers: OptionSet {
    public var rawValue: Int

    public init(rawValue: Int) { self.rawValue = rawValue }

    public static let readOnly = EntityPropertyModifiers(rawValue: 1)
    public static let async = EntityPropertyModifiers(rawValue: 2)
}

extension EntityProperty: CustomStringConvertible {
    final public var description: String { stored.map { "\($0)" } ?? "nil" }
}

extension EntityProperty: Codable where Value: Decodable, Value: Encodable {
    public convenience init(from decoder: any Decoder) throws {
        self.init(named: nil)
        wrappedValue = try Value(from: decoder)
    }

    final public func encode(to encoder: any Encoder) throws { try wrappedValue.encode(to: encoder) }
}
