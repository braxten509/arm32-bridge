// What may be a parameter or a result of an intent, and how other values are turned into it.
//
// Used by the parameters, results and entities beside this file.
// Uses Foundation's value types.
//
// Main parts, in order: resolvers and their lists, the value protocol, plain values, lists and optionals, and ids.

@_exported import AppIntents
import CoreGraphics
import Foundation

public protocol Resolver: Hashable, Sendable {
    associatedtype Input: _IntentValue
    associatedtype Output: _IntentValue

    func resolve(from input: Input, context: IntentParameterContext<Output>) async throws -> Output?
}

extension Resolver {
    public typealias Context = IntentParameterContext
}

public protocol ResolverSpecification: Hashable, Sendable, Sequence where Element == any Resolver {
    associatedtype Output: _IntentValue
}

@resultBuilder
public enum ResolverSpecificationBuilder<Property> where Property: _IntentValue {}

public struct EmptyResolverSpecification<Value>: ResolverSpecification where Value: _IntentValue {
    public typealias Output = Value
    public typealias Element = any Resolver
    public typealias Iterator = IndexingIterator<[any Resolver]>

    public init() {}

    public func makeIterator() -> IndexingIterator<[any Resolver]> { [any Resolver]().makeIterator() }

    public static func == (a: EmptyResolverSpecification<Value>, b: EmptyResolverSpecification<Value>) -> Bool { true }

    public func hash(into hasher: inout Hasher) {}
}

public protocol _IntentValue {
    associatedtype ValueType: _IntentValue = Self
    associatedtype UnwrappedType: _IntentValue = Self
    associatedtype Specification: ResolverSpecification

    static var defaultResolverSpecification: Specification { get }
}

extension Int: _IntentValue {
    public typealias ValueType = Int
    public typealias UnwrappedType = Int
    public static var defaultResolverSpecification: some ResolverSpecification { EmptyResolverSpecification<Int>() }
}

extension Double: _IntentValue {
    public typealias ValueType = Double
    public typealias UnwrappedType = Double
    public static var defaultResolverSpecification: some ResolverSpecification { EmptyResolverSpecification<Double>() }
}

extension Bool: _IntentValue {
    public typealias ValueType = Bool
    public typealias UnwrappedType = Bool
    public static var defaultResolverSpecification: some ResolverSpecification { EmptyResolverSpecification<Bool>() }
}

extension String: _IntentValue {
    public typealias ValueType = String
    public typealias UnwrappedType = String
    public static var defaultResolverSpecification: some ResolverSpecification { EmptyResolverSpecification<String>() }
}

extension Date: _IntentValue {
    public typealias ValueType = Date
    public typealias UnwrappedType = Date
    public static var defaultResolverSpecification: some ResolverSpecification { EmptyResolverSpecification<Date>() }
}

extension URL: _IntentValue {
    public typealias ValueType = URL
    public typealias UnwrappedType = URL
    public static var defaultResolverSpecification: some ResolverSpecification { EmptyResolverSpecification<URL>() }
}

extension AttributedString: _IntentValue {
    public typealias ValueType = AttributedString
    public typealias UnwrappedType = AttributedString
    public static var defaultResolverSpecification: some ResolverSpecification {
        EmptyResolverSpecification<AttributedString>()
    }
}

extension DateComponents: _IntentValue {
    public typealias ValueType = DateComponents
    public typealias UnwrappedType = DateComponents
    public static var defaultResolverSpecification: some ResolverSpecification {
        EmptyResolverSpecification<DateComponents>()
    }
}

extension Duration: _IntentValue {
    public typealias ValueType = Duration
    public typealias UnwrappedType = Duration
    public static var defaultResolverSpecification: some ResolverSpecification {
        EmptyResolverSpecification<Duration>()
    }
}

extension Measurement: _IntentValue {
    public typealias ValueType = Measurement<UnitType>
    public typealias UnwrappedType = Measurement<UnitType>
    public static var defaultResolverSpecification: some ResolverSpecification {
        EmptyResolverSpecification<Measurement<UnitType>>()
    }
}

extension Never: _IntentValue {
    public typealias ValueType = Never
    public typealias UnwrappedType = Never
    public typealias Specification = EmptyResolverSpecification<Never>
    public static var defaultResolverSpecification: EmptyResolverSpecification<Never> { EmptyResolverSpecification() }
}

extension Array: _IntentValue where Element: _IntentValue {
    public typealias ValueType = Element
    public typealias UnwrappedType = [Element]
    public typealias Specification = EmptyResolverSpecification<[Element]>
    public static var defaultResolverSpecification: EmptyResolverSpecification<[Element]> {
        EmptyResolverSpecification()
    }
}

extension Set: _IntentValue where Element: _IntentValue {
    public typealias ValueType = Element
    public typealias UnwrappedType = Set<Element>
    public static var defaultResolverSpecification: some ResolverSpecification {
        EmptyResolverSpecification<Set<Element>>()
    }
}

extension Optional: _IntentValue where Wrapped: _IntentValue {
    public typealias ValueType = Wrapped.ValueType
    public typealias UnwrappedType = Wrapped.UnwrappedType
    public typealias Specification = Wrapped.UnwrappedType.Specification
    public static var defaultResolverSpecification: Wrapped.UnwrappedType.Specification {
        Wrapped.UnwrappedType.defaultResolverSpecification
    }
}

public protocol EntityIdentifierConvertible {
    var entityIdentifierString: String { get }

    static func entityIdentifier(for entityIdentifierString: String) -> Self?
}

extension String: EntityIdentifierConvertible {
    public var entityIdentifierString: String { self }

    public static func entityIdentifier(for entityIdentifierString: String) -> String? { entityIdentifierString }
}

extension UUID: EntityIdentifierConvertible {
    public var entityIdentifierString: String { uuidString }

    public static func entityIdentifier(for entityIdentifierString: String) -> UUID? {
        UUID(uuidString: entityIdentifierString)
    }
}

extension Int: EntityIdentifierConvertible {
    public var entityIdentifierString: String { String(self) }

    public static func entityIdentifier(for entityIdentifierString: String) -> Int? { Int(entityIdentifierString) }
}

extension Float: EntityIdentifierConvertible {
    public var entityIdentifierString: String { String(self) }

    public static func entityIdentifier(for entityIdentifierString: String) -> Float? { Float(entityIdentifierString) }
}
