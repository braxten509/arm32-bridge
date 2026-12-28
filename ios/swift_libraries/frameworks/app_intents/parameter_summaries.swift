// The sentence that describes an intent's parameters, and how it changes with their values.
//
// Used by intents' `parameterSummary`; the Shortcuts app and the widget editor would show it.
// Uses the parameter wrappers.
//
// Main parts, in order: the protocol and its builders, the plain summary and its sentence, conditions, and cases.

import Foundation

public protocol ParameterSummary {
    associatedtype Intent: AppIntent
}

extension Never: ParameterSummary {
    public typealias Intent = Never
}

@resultBuilder
public enum ParameterSummaryBuilder<Intent> where Intent: AppIntent {
    public static func buildExpression<Summary: ParameterSummary>(_ expression: Summary) -> Summary
    where Intent == Summary.Intent {
        expression
    }

    public static func buildBlock<Summary: ParameterSummary>(_ block: Summary) -> Summary
    where Intent == Summary.Intent {
        block
    }
}

public struct ParameterSummaryString<Intent>: ExpressibleByStringInterpolation where Intent: AppIntent {
    let pieces: [String]

    public init(_ value: String) { pieces = [value] }

    public init(stringLiteral value: String) { self.init(value) }

    public init(stringInterpolation: ParameterSummaryString<Intent>.StringInterpolation) {
        pieces = stringInterpolation.pieces
    }

    public struct StringInterpolation: StringInterpolationProtocol {
        public typealias StringLiteralType = String

        var pieces: [String] = []

        public init(literalCapacity: Int, interpolationCount: Int) {
            pieces.reserveCapacity(interpolationCount * 2 + 1)
        }

        public mutating func appendLiteral(_ literal: String) { pieces.append(literal) }

        public mutating func appendInterpolation<ValueType: _IntentValue & Sendable, Subject>(_ subject: Subject)
        where Subject: KeyPath<Intent, IntentParameter<ValueType>> {
            pieces.append("${}")
        }
    }
}

public struct IntentParameterSummary<Intent>: ParameterSummary where Intent: AppIntent {
    let sentence: ParameterSummaryString<Intent>?
    let others: [PartialKeyPath<Intent>]

    public init(
        _ string: ParameterSummaryString<Intent>, table: String? = nil,
        @IntentParameterSummary<Intent>.ParameterKeyPathsBuilder
        _ additionalParameterKeyPaths: () -> [PartialKeyPath<Intent>]
    ) {
        sentence = string
        others = additionalParameterKeyPaths()
    }

    public init(_ string: ParameterSummaryString<Intent>, table: String? = nil) {
        sentence = string
        others = []
    }

    public init(
        @IntentParameterSummary<Intent>.ParameterKeyPathsBuilder
        _ additionalParameterKeyPaths: () -> [PartialKeyPath<Intent>]
    ) {
        sentence = nil
        others = additionalParameterKeyPaths()
    }

    public init() {
        sentence = nil
        others = []
    }

    @resultBuilder
    public enum ParameterKeyPathsBuilder {
        public static func buildExpression<ValueType: _IntentValue & Sendable>(
            _ expression: KeyPath<Intent, IntentParameter<ValueType>>
        ) -> PartialKeyPath<Intent> {
            expression
        }

        public static func buildBlock(_ blocks: PartialKeyPath<Intent>...) -> [PartialKeyPath<Intent>] { blocks }
    }
}

public enum HasValueComparisonOperator {
    case hasNoValue
    case hasAnyValue
}

public enum EquatableComparisonOperator {
    case notEqualTo
    case equalTo
}

public enum OneOfComparisonOperator {
    case oneOf
}

public enum ComparableComparisonOperator {
    case lessThan
    case lessThanOrEqualTo
    case greaterThan
    case greaterThanOrEqualTo
}

public enum StringComparisonOperator {
    case doesNotContain
    case contains
    case hasPrefix
    case hasSuffix
}

public struct ParameterSummaryWhenCondition<Intent, WhenCondition, Otherwise>: ParameterSummary
where Intent: AppIntent, WhenCondition: ParameterSummary, Otherwise: ParameterSummary {
    let when: WhenCondition
    let otherwise: Otherwise

    public init<Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, _ comparisonOperator: HasValueComparisonOperator,
        @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<ValueType: Equatable, Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, _ comparisonOperator: EquatableComparisonOperator, _ value: ValueType,
        @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where ValueType == Parameter.Value {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<ValueType, Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, _ comparisonOperator: OneOfComparisonOperator,
        _ values: [ValueType.ValueType], @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where ValueType == Parameter.Value, ValueType.ValueType: Equatable {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<ValueType: Comparable, Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, _ comparisonOperator: ComparableComparisonOperator, _ value: ValueType,
        @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where ValueType == Parameter.Value {
        self.when = when()
        self.otherwise = otherwise()
    }
}

public protocol _ParameterSummarySwitchCase {
    associatedtype Intent: AppIntent
    associatedtype Value: _IntentValue
    associatedtype Summary: ParameterSummary
}

public struct ParameterSummaryCaseCondition<Intent, Value, Summary>: _ParameterSummarySwitchCase
where Intent: AppIntent, Value: _IntentValue, Summary: ParameterSummary {
    let values: [Value]
    let summary: Summary

    public init(_ value: Value, @ParameterSummaryBuilder<Intent> _ parameterSummary: () -> Summary) {
        values = [value]
        summary = parameterSummary()
    }

    public init(_ value: [Value], @ParameterSummaryBuilder<Intent> _ parameterSummary: () -> Summary) {
        values = value
        summary = parameterSummary()
    }
}

public struct ParameterSummaryDefaultCaseCondition<Intent, Value, Summary>: _ParameterSummarySwitchCase
where Intent: AppIntent, Value: _IntentValue, Summary: ParameterSummary {
    let summary: Summary

    public init(@ParameterSummaryBuilder<Intent> _ parameterSummary: () -> Summary) {
        summary = parameterSummary()
    }
}

public struct ParameterSummaryTupleCaseCondition<Intent, Value, ValueType>: _ParameterSummarySwitchCase
where Intent: AppIntent, Value: _IntentValue {
    public typealias Summary = Never

    let cases: ValueType
}

@resultBuilder
public enum ParameterSummaryCaseBuilder<Intent, Value> where Intent: AppIntent, Value: _IntentValue {
    public static func buildExpression<C0: _ParameterSummarySwitchCase>(_ expression: C0) -> C0
    where Intent == C0.Intent, Value == C0.Value {
        expression
    }

    public static func buildBlock<C0: _ParameterSummarySwitchCase>(_ c0: C0) -> C0
    where Intent == C0.Intent, Value == C0.Value {
        c0
    }

    public static func buildBlock<C0: _ParameterSummarySwitchCase, C1: _ParameterSummarySwitchCase>(
        _ c0: C0, _ c1: C1
    ) -> ParameterSummaryTupleCaseCondition<Intent, Value, (C0, C1)>
    where Intent == C0.Intent, Value == C0.Value, Intent == C1.Intent, Value == C1.Value {
        ParameterSummaryTupleCaseCondition(cases: (c0, c1))
    }

    public static func buildBlock<
        C0: _ParameterSummarySwitchCase, C1: _ParameterSummarySwitchCase, C2: _ParameterSummarySwitchCase
    >(_ c0: C0, _ c1: C1, _ c2: C2) -> ParameterSummaryTupleCaseCondition<Intent, Value, (C0, C1, C2)>
    where
        Intent == C0.Intent, Value == C0.Value, Intent == C1.Intent, Value == C1.Value, Intent == C2.Intent,
        Value == C2.Value
    {
        ParameterSummaryTupleCaseCondition(cases: (c0, c1, c2))
    }
}

public struct ParameterSummarySwitchCondition<Intent, Value, CaseCondition>: ParameterSummary
where Intent: AppIntent, Value: _IntentValue, CaseCondition: _ParameterSummarySwitchCase {
    let cases: CaseCondition

    public enum WidgetFamily {
        case widgetFamily
    }

    public init(
        _ keyPath: KeyPath<Intent, IntentParameter<Value>>,
        @ParameterSummaryCaseBuilder<Intent, Value> _ builder: () -> CaseCondition
    ) {
        cases = builder()
    }

    public init(
        _ widgetFamily: ParameterSummarySwitchCondition<Intent, Value, CaseCondition>.WidgetFamily,
        @ParameterSummaryCaseBuilder<Intent, IntentWidgetFamily> _ builder: () -> CaseCondition
    ) where Value == IntentWidgetFamily {
        cases = builder()
    }
}

extension AppIntent {
    public typealias Switch<Value, CaseCondition> = ParameterSummarySwitchCondition<Self, Value, CaseCondition>
    where Value: _IntentValue, CaseCondition: _ParameterSummarySwitchCase
}
