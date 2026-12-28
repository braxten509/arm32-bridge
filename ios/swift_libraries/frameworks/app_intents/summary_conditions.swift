// The conditions of a parameter summary that compare an entity's id, the widget's size, or an optional value.
//
// Used by intents' `parameterSummary`; the Shortcuts app and the widget editor would follow them.
// Uses `parameter_summaries.swift`, which holds the condition and its other forms.
//
// Main parts, in order: optional values, entity ids, and widget sizes.

extension ParameterSummaryWhenCondition {
    @_disfavoredOverload
    public init<ValueType, Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, _ comparisonOperator: EquatableComparisonOperator,
        _ value: ValueType.ValueType, @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where ValueType: ExpressibleByNilLiteral, ValueType == Parameter.Value, ValueType.ValueType: Equatable {
        self.when = when()
        self.otherwise = otherwise()
    }

    @_disfavoredOverload
    public init<Value, Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, _ comparisonOperator: ComparableComparisonOperator,
        _ value: Value.ValueType, @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where Value: ExpressibleByNilLiteral, Value == Parameter.Value, Value.ValueType: Comparable {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, identifier comparisonOperator: OneOfComparisonOperator,
        _ values: [String], @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where Parameter.Value.ValueType: AppEntity {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, identifier comparisonOperator: OneOfComparisonOperator,
        _ values: [Parameter.Value.ValueType.ID], @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where Parameter.Value.ValueType: AppEntity, Parameter.Value.ValueType.ID == Int {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, identifier comparisonOperator: EquatableComparisonOperator,
        _ value: String, @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where Parameter.Value.ValueType: AppEntity {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, identifier comparisonOperator: EquatableComparisonOperator,
        _ value: Parameter.Value.ValueType.ID, @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where Parameter.Value.ValueType: AppEntity, Parameter.Value.ValueType.ID == Int {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<IntentType: AppIntent, Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<IntentType, Parameter>, identifier comparisonOperator: StringComparisonOperator,
        _ value: String, @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where Parameter.Value.ValueType: AppEntity {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<IntentType: AppIntent, Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<IntentType, Parameter>, identifier comparisonOperator: ComparableComparisonOperator,
        _ value: Parameter.Value.ValueType.ID, @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where Parameter.Value.ValueType: AppEntity, Parameter.Value.ValueType.ID == Int {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, identifier comparisonOperator: StringComparisonOperator,
        _ value: String, @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where Parameter.Value.ValueType: AppEntity {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init<Parameter: AnyIntentValue>(
        _ keyPath: KeyPath<Intent, Parameter>, identifier comparisonOperator: ComparableComparisonOperator,
        _ value: Parameter.Value.ValueType.ID, @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) where Parameter.Value.ValueType: AppEntity, Parameter.Value.ValueType.ID == Int {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init(
        widgetFamily comparisonOperator: OneOfComparisonOperator, _ values: [IntentWidgetFamily],
        @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) {
        self.when = when()
        self.otherwise = otherwise()
    }

    public init(
        widgetFamily comparisonOperator: EquatableComparisonOperator, _ value: IntentWidgetFamily,
        @ParameterSummaryBuilder<Intent> _ when: () -> WhenCondition,
        @ParameterSummaryBuilder<Intent> otherwise: () -> Otherwise
    ) {
        self.when = when()
        self.otherwise = otherwise()
    }
}
