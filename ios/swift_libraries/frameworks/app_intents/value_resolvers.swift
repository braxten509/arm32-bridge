// The ready-made ways of turning one kind of value into another, and range checks on numbers.
//
// Used by apps' own `resolvers:` lists and by parameters that declare a range.
// Uses the resolver protocol in `intent_values.swift`. Nothing on this phone asks a resolver to run by itself.
//
// Main parts, in order: range checks, numbers, yes and no, texts and addresses, and nothing.

import Foundation

public protocol RangeComparableProperty: _IntentValue, Comparable {}

extension Int: RangeComparableProperty {}
extension Double: RangeComparableProperty {}

public protocol RangeCheckingResolver: Resolver {}

extension RangeCheckingResolver {
    /// Throws the "needs another value" error when the value is outside the parameter's declared range.
    public func checkParameterRangeContains<Value: RangeComparableProperty>(
        value: Value, context: IntentParameterContext<Output>
    ) throws where Value == Output.ValueType, Output: Sendable {
        let declared = context.parameter.setup.choices["inclusiveRange"]
        guard let range = declared as? (lowerBound: Value, upperBound: Value) else { return }
        if value < range.lowerBound || value > range.upperBound { throw context.needsValueError() }
    }
}

public struct IntResolver: RangeCheckingResolver {
    public typealias Input = Int
    public typealias Output = Int

    public func resolve(from input: Int, context: IntentParameterContext<Int>) async throws -> Int? {
        try checkParameterRangeContains(value: input, context: context)
        return input
    }
}

public struct IntFromStringResolver: RangeCheckingResolver {
    public typealias Input = String
    public typealias Output = Int

    public var radix: Int

    public init(radix: Int = 10) { self.radix = radix }

    public func resolve(from input: String, context: IntentParameterContext<Int>) async throws -> Int? {
        guard let value = Int(input.trimmingCharacters(in: .whitespaces), radix: radix) else { return nil }
        try checkParameterRangeContains(value: value, context: context)
        return value
    }
}

public struct IntFromDoubleResolver: RangeCheckingResolver {
    public typealias Input = Double
    public typealias Output = Int

    public var roundingRule: FloatingPointRoundingRule

    public init(roundingRule: FloatingPointRoundingRule = .towardZero) { self.roundingRule = roundingRule }

    public func resolve(from input: Double, context: IntentParameterContext<Int>) async throws -> Int? {
        guard let value = Int(exactly: input.rounded(roundingRule)) else { return nil }
        try checkParameterRangeContains(value: value, context: context)
        return value
    }
}

public struct DoubleResolver: RangeCheckingResolver {
    public typealias Input = Double
    public typealias Output = Double

    public func resolve(from input: Double, context: IntentParameterContext<Double>) async throws -> Double? {
        try checkParameterRangeContains(value: input, context: context)
        return input
    }
}

public struct DoubleFromStringResolver: RangeCheckingResolver {
    public typealias Input = String
    public typealias Output = Double

    public func resolve(from input: String, context: IntentParameterContext<Double>) async throws -> Double? {
        guard let value = Double(input.trimmingCharacters(in: .whitespaces)) else { return nil }
        try checkParameterRangeContains(value: value, context: context)
        return value
    }
}

public struct DoubleFromIntResolver: RangeCheckingResolver {
    public typealias Input = Int
    public typealias Output = Double

    public func resolve(from input: Int, context: IntentParameterContext<Double>) async throws -> Double? {
        let value = Double(input)
        try checkParameterRangeContains(value: value, context: context)
        return value
    }
}

public struct BoolFromStringResolver: Resolver {
    public typealias Input = String
    public typealias Output = Bool

    public func resolve(from input: String, context: IntentParameterContext<Bool>) async throws -> Bool? {
        switch input.trimmingCharacters(in: .whitespaces).lowercased() {
        case "true", "yes", "on", "1": true
        case "false", "no", "off", "0": false
        default: nil
        }
    }
}

public struct StringFromIntResolver<Input, Output>: Resolver
where Input: _IntentValue, Output: _IntentValue, Output.ValueType == String {
    public func resolve(from input: Input, context: IntentParameterContext<Output>) async throws -> Output? {
        String(describing: input) as? Output
    }
}

public struct StringFromDoubleResolver: Resolver {
    public typealias Input = Double
    public typealias Output = String

    public func resolve(from input: Double, context: IntentParameterContext<String>) async throws -> String? {
        String(input)
    }
}

public struct URLFromStringResolver: Resolver {
    public typealias Input = String
    public typealias Output = URL

    public func resolve(from input: String, context: IntentParameterContext<URL>) async throws -> URL? {
        URL(string: input)
    }
}

public struct AttributedStringFromStringResolver: Resolver {
    public typealias Input = String
    public typealias Output = AttributedString

    public func resolve(
        from input: String, context: IntentParameterContext<AttributedString>
    ) async throws -> AttributedString? {
        AttributedString(input)
    }
}

extension NSNull: _IntentValue {
    public typealias ValueType = NSNull
    public typealias UnwrappedType = NSNull

    public static var defaultResolverSpecification: some ResolverSpecification { EmptyResolverSpecification<NSNull>() }

    public struct NullResolver: Resolver {
        public typealias Input = NSNull
        public typealias Output = NSNull

        public func resolve(from input: NSNull, context: IntentParameterContext<NSNull>) async throws -> NSNull? {
            input
        }
    }
}
