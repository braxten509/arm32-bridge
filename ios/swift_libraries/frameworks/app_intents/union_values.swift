// A value that is one of several kinds, with the fixed list that names the kinds.
//
// Used by apps' enums made with `@UnionValue`, and by the parameters and summaries declared with them.
// Uses the display representations and `AppEnum`.
//
// Main parts, in order: the value, its list of cases, and the parameter summaries that depend on the case.

import Foundation

public protocol AppUnionValue: TypeDisplayRepresentable {
    associatedtype Cases: AppUnionValueCasesProviding where Self == Cases.UnionValue

    static var caseDisplayRepresentations: [Cases: DisplayRepresentation] { get }
}

extension AppUnionValue {
    public static var typeDisplayRepresentation: TypeDisplayRepresentation {
        TypeDisplayRepresentation(name: LocalizedStringResource(stringLiteral: "\(Self.self)"))
    }

    public static var caseDisplayRepresentations: [Cases: DisplayRepresentation] { [:] }
}

public protocol AppUnionValueCasesProviding: AppEnum {
    associatedtype UnionValue: AppUnionValue where Self == UnionValue.Cases
}

extension AppUnionValueCasesProviding {
    public static var typeDisplayRepresentation: TypeDisplayRepresentation { UnionValue.typeDisplayRepresentation }

    public static var caseDisplayRepresentations: [Self: DisplayRepresentation] {
        UnionValue.caseDisplayRepresentations
    }
}

extension ParameterSummarySwitchCondition {
    public init(
        _ keyPath: KeyPath<Intent, IntentParameter<Value>>,
        @ParameterSummaryCaseBuilder<Intent, Value.ValueType.Cases> _ builder: () -> CaseCondition
    ) where Value: Sendable, Value.ValueType: AppUnionValue {
        cases = builder()
    }
}

extension ParameterSummaryWhenCondition {
    public init<ValueType, Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, _ comparisonOperator: EquatableComparisonOperator,
        _ value: ValueType.ValueType.Cases, @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where ValueType == Parameter.Value, ValueType.ValueType: AppUnionValue {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<ValueType, Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, _ comparisonOperator: EquatableComparisonOperator,
        _ value: ValueType.ValueType.Cases, @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where ValueType: ExpressibleByNilLiteral, ValueType == Parameter.Value, ValueType.ValueType: AppUnionValue {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<ValueType, Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, _ comparisonOperator: OneOfComparisonOperator,
        _ values: [ValueType.ValueType.Cases], @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where ValueType == Parameter.Value, ValueType.ValueType: AppUnionValue {
        self.when = when()
        self.otherwise = otherwise()
    }
}
