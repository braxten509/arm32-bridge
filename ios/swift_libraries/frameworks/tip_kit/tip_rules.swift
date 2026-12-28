// Rules that say when a tip may show, made from predicate expressions.
//
// Used by apps' tips, mostly through the `#Rule` macro, whose expansion calls these.
// Uses Foundation's predicate expressions, events and parameters.
//
// Main parts, in order: rules, their builder, the event predicate expressions, then donation filters.

import Foundation

extension Tips {
    public struct Rule: Sendable {
        let holds: @Sendable () -> Bool

        public init(_ operation: CompoundOperation, _ rules: [Tips.Rule]) {
            switch operation {
            case .conjunction: holds = { rules.allSatisfy { $0.holds() } }
            case .disjunction: holds = { rules.contains { $0.holds() } }
            }
        }

        public init<Donation>(
            _ event: Tips.Event<Donation>,
            _ eventBuilder: (PredicateExpressions.Variable<Tips.Event<Donation>>) -> any EventPredicateExpression<Bool>
        ) where Donation: Decodable, Donation: Encodable, Donation: Sendable {
            let variable = PredicateExpressions.Variable<Tips.Event<Donation>>()
            let held = UnsafeHolder((variable, eventBuilder(variable)))
            holds = {
                let (variable, expression) = held.value
                return (try? expression.evaluate(PredicateBindings((variable, event)))) ?? false
            }
        }

        public init<Value>(
            _ parameter: Tips.Parameter<Value>,
            _ parameterBuilder: (PredicateExpressions.Variable<Value>) -> any StandardPredicateExpression<Bool>
        ) where Value: Decodable, Value: Encodable, Value: Sendable {
            let variable = PredicateExpressions.Variable<Value>()
            let held = UnsafeHolder((variable, parameterBuilder(variable)))
            holds = {
                let (variable, expression) = held.value
                return (try? expression.evaluate(PredicateBindings((variable, parameter.wrappedValue)))) ?? false
            }
        }

        public enum CompoundOperation: Sendable {
            case disjunction
            case conjunction
        }
    }

    public protocol RuleInput {
        associatedtype Value
    }

    @resultBuilder
    public struct RuleBuilder {
        public static func buildBlock() -> [Tips.Rule] {
            []
        }

        public static func buildExpression(_ child: Tips.Rule) -> [Tips.Rule] {
            [child]
        }

        @_disfavoredOverload
        public static func buildExpression(_ child: Tips.Rule?) -> [Tips.Rule] {
            child.map { [$0] } ?? []
        }

        public static func buildExpression(_ child: [Tips.Rule]) -> [Tips.Rule] {
            child
        }

        @_disfavoredOverload
        public static func buildExpression(_ child: [Tips.Rule?]) -> [Tips.Rule] {
            child.compactMap { $0 }
        }

        public static func buildEither(first: [Tips.Rule]) -> [Tips.Rule] {
            first
        }

        public static func buildEither(second: [Tips.Rule]) -> [Tips.Rule] {
            second
        }

        public static func buildOptional(_ component: Tips.Rule?) -> [Tips.Rule] {
            component.map { [$0] } ?? []
        }

        public static func buildOptional(_ component: [Tips.Rule?]) -> [Tips.Rule] {
            component.compactMap { $0 }
        }

        public static func buildPartialBlock(first: [Tips.Rule]) -> [Tips.Rule] {
            first
        }

        public static func buildPartialBlock(accumulated: [Tips.Rule], next: [Tips.Rule]) -> [Tips.Rule] {
            accumulated + next
        }
    }
}

extension Tips.RuleBuilder: Sendable {}
extension Tips.Rule.CompoundOperation: Equatable {}
extension Tips.Rule.CompoundOperation: Hashable {}

extension Tips.Parameter: Tips.RuleInput {}

extension Tips.Event: Tips.RuleInput {
    public typealias Value = Tips.Event<DonationInfo>
}

/// Keeps a value that only is read after it was made.
struct UnsafeHolder<Value>: @unchecked Sendable {
    let value: Value

    init(_ value: Value) {
        self.value = value
    }
}

public protocol EventPredicateExpression<Output>: PredicateExpression {}

extension PredicateExpressions.Equal: EventPredicateExpression
where LHS: EventPredicateExpression, RHS: EventPredicateExpression {}
extension PredicateExpressions.NotEqual: EventPredicateExpression
where LHS: EventPredicateExpression, RHS: EventPredicateExpression {}
extension PredicateExpressions.Comparison: EventPredicateExpression
where LHS: EventPredicateExpression, RHS: EventPredicateExpression {}
extension PredicateExpressions.KeyPath: EventPredicateExpression where Root: EventPredicateExpression {}
extension PredicateExpressions.Value: EventPredicateExpression {}
extension PredicateExpressions.Variable: EventPredicateExpression {}

extension PredicateExpressions {
    public enum DonationFilterOperator: Codable, Sendable {
        case equal
        case notEqual
        case lessThan
        case lessThanOrEqual
        case greaterThan
        case greaterThanOrEqual

        private var number: Int {
            switch self {
            case .equal: 0
            case .notEqual: 1
            case .lessThan: 2
            case .lessThanOrEqual: 3
            case .greaterThan: 4
            case .greaterThanOrEqual: 5
            }
        }

        public func encode(to encoder: any Encoder) throws {
            var container = encoder.singleValueContainer()
            try container.encode(number)
        }

        public init(from decoder: any Decoder) throws {
            let all: [DonationFilterOperator] = [
                .equal, .notEqual, .lessThan, .lessThanOrEqual, .greaterThan, .greaterThanOrEqual,
            ]
            let number = try decoder.singleValueContainer().decode(Int.self)
            self = all[max(0, min(all.count - 1, number))]
        }
    }

    public struct DonationFilter<DonationInfo, Value, Input>: EventPredicateExpression, Sendable
    where DonationInfo: Decodable, DonationInfo: Encodable, DonationInfo: Sendable, Value: Decodable,
        Value: Encodable, Value: Sendable, Input: Sendable, Input: EventPredicateExpression,
        Input.Output == [Tips.Event<DonationInfo>.Donation] {
        public typealias Output = [Tips.Event<DonationInfo>.Donation]

        let input: Input
        let path: UnsafeHolder<Swift.KeyPath<DonationInfo, Value>>
        let comparison: DonationFilterOperator
        let value: Value

        public func evaluate(_ bindings: PredicateBindings) throws -> [Tips.Event<DonationInfo>.Donation] {
            try input.evaluate(bindings).filter { donation in
                compares(donation.info[keyPath: path.value], value, comparison)
            }
        }
    }

    public static func build_DonationFilter<DonationInfo, Input, Value>(
        _ input: Input, keyPath: Swift.KeyPath<DonationInfo, Value>, op: DonationFilterOperator, value: Value
    ) -> DonationFilter<DonationInfo, Value, Input>
    where DonationInfo: Decodable, DonationInfo: Encodable, DonationInfo: Sendable, Input: Sendable,
        Input: EventPredicateExpression, Value: Decodable, Value: Encodable, Value: Sendable,
        Input.Output == [Tips.Event<DonationInfo>.Donation] {
        DonationFilter(input: input, path: UnsafeHolder(keyPath), comparison: op, value: value)
    }

    public struct DonatedWithin<DonationInfo, Input>: EventPredicateExpression, Sendable
    where DonationInfo: Decodable, DonationInfo: Encodable, DonationInfo: Sendable, Input: Sendable,
        Input: EventPredicateExpression, Input.Output == [Tips.Event<DonationInfo>.Donation] {
        public typealias Output = [Tips.Event<DonationInfo>.Donation]

        let input: Input
        let range: Tips.DonationTimeRange

        public func evaluate(_ bindings: PredicateBindings) throws -> [Tips.Event<DonationInfo>.Donation] {
            try input.evaluate(bindings).donatedWithin(range)
        }
    }

    public static func build_donatedWithin<DonationInfo, Input>(
        _ input: Input, _ timeRange: Tips.DonationTimeRange
    ) -> DonatedWithin<DonationInfo, Input>
    where DonationInfo: Decodable, DonationInfo: Encodable, DonationInfo: Sendable, Input: Sendable,
        Input: EventPredicateExpression, Input.Output == [Tips.Event<DonationInfo>.Donation] {
        DonatedWithin(input: input, range: timeRange)
    }

    public struct LargestSubset<DonationInfo, Value, Input>: EventPredicateExpression, Sendable
    where DonationInfo: Decodable, DonationInfo: Encodable, DonationInfo: Sendable, Value: Decodable,
        Value: Encodable, Value: Hashable, Value: Sendable, Input: Sendable, Input: EventPredicateExpression,
        Input.Output == [Tips.Event<DonationInfo>.Donation] {
        public typealias Output = [Tips.Event<DonationInfo>.Donation]

        let input: Input
        let path: UnsafeHolder<Swift.KeyPath<DonationInfo, Value>>

        public func evaluate(_ bindings: PredicateBindings) throws -> [Tips.Event<DonationInfo>.Donation] {
            try input.evaluate(bindings).largestSubset(groupedBy: path.value)
        }
    }

    public static func build_largestSubset<DonationInfo, Input, Value>(
        _ input: Input, groupedBy keyPath: Swift.KeyPath<DonationInfo, Value>
    ) -> LargestSubset<DonationInfo, Value, Input>
    where DonationInfo: Decodable, DonationInfo: Encodable, DonationInfo: Sendable, Input: Sendable,
        Input: EventPredicateExpression, Value: Decodable, Value: Encodable, Value: Hashable, Value: Sendable,
        Input.Output == [Tips.Event<DonationInfo>.Donation] {
        LargestSubset(input: input, path: UnsafeHolder(keyPath))
    }

    public struct SmallestSubset<DonationInfo, Value, Input>: EventPredicateExpression, Sendable
    where DonationInfo: Decodable, DonationInfo: Encodable, DonationInfo: Sendable, Value: Decodable,
        Value: Encodable, Value: Hashable, Value: Sendable, Input: Sendable, Input: EventPredicateExpression,
        Input.Output == [Tips.Event<DonationInfo>.Donation] {
        public typealias Output = [Tips.Event<DonationInfo>.Donation]

        let input: Input
        let path: UnsafeHolder<Swift.KeyPath<DonationInfo, Value>>

        public func evaluate(_ bindings: PredicateBindings) throws -> [Tips.Event<DonationInfo>.Donation] {
            try input.evaluate(bindings).smallestSubset(groupedBy: path.value)
        }
    }

    public static func build_smallestSubset<DonationInfo, Input, Value>(
        _ input: Input, groupedBy keyPath: Swift.KeyPath<DonationInfo, Value>
    ) -> SmallestSubset<DonationInfo, Value, Input>
    where DonationInfo: Decodable, DonationInfo: Encodable, DonationInfo: Sendable, Input: Sendable,
        Input: EventPredicateExpression, Value: Decodable, Value: Encodable, Value: Hashable, Value: Sendable,
        Input.Output == [Tips.Event<DonationInfo>.Donation] {
        SmallestSubset(input: input, path: UnsafeHolder(keyPath))
    }
}

extension PredicateExpressions.DonationFilterOperator: Equatable {}
extension PredicateExpressions.DonationFilterOperator: Hashable {}

/// Compares two values of which only their being written out is promised.
private func compares<Value: Encodable>(
    _ left: Value, _ right: Value, _ comparison: PredicateExpressions.DonationFilterOperator
) -> Bool {
    func order<Ordered: Comparable>(_ first: Ordered, _ second: Any) -> Int? {
        guard let second = second as? Ordered else { return nil }
        return first == second ? 0 : (first < second ? -1 : 1)
    }
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.sortedKeys]
    let same = (try? encoder.encode([left])) == (try? encoder.encode([right]))
    var ordering: Int?
    if let ordered = left as? any Comparable {
        ordering = order(ordered, right)
    }
    switch comparison {
    case .equal: return same
    case .notEqual: return !same
    case .lessThan: return ordering == -1
    case .lessThanOrEqual: return ordering == -1 || same
    case .greaterThan: return ordering == 1
    case .greaterThanOrEqual: return ordering == 1 || same
    }
}
