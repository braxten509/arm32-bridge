// The declarations that `@Parameter` uses for one kind of value or another (fifth part).
//
// Used by apps' intents. Made by `differences/programs/make_parameter_initialisers.py`.
// Uses `intent_parameter.swift`; every one of them only records what was declared.
//
// Main parts, in order: one extension per kind of value.

import CoreLocation
import CoreSpotlight
import Foundation
import UniformTypeIdentifiers

extension IntentParameter where Value.ValueType == Date {
    public convenience init<Spec, OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Date {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any],
                optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    ) where OptionsProvider : DynamicOptionsProvider, OptionsProvider.DefaultValue.ValueType == Date {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any],
                optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Spec, OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Date {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any],
                optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    ) where OptionsProvider : DynamicOptionsProvider, OptionsProvider.DefaultValue.ValueType == Date {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any],
                optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Spec, OptionsProvider>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Date {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any],
                optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }
}

extension IntentParameterContext where Value.ValueType == Date {
    public var dateKind: IntentParameter<Value>.DateKind? {
        parameter.dateKind
    }
}

extension IntentParameter where Value.ValueType == DateComponents {
    final public var dateKind: IntentParameter<Value>.DateKind? {
        setup.choices["dateKind"] as? IntentParameter<Value>.DateKind
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any]),
            defaultValue: nil)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any]),
            defaultValue: nil)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == DateComponents {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any],
                optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init<Spec, OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == DateComponents {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any],
                optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == DateComponents {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any],
                optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Spec, OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == DateComponents {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any],
                optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == DateComponents {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any],
                optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Spec, OptionsProvider>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        kind: _const IntentParameter<Value>.DateKind = .dateTime,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == DateComponents {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any],
                optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }
}

extension IntentParameterContext where Value.ValueType == DateComponents {
    public var dateKind: IntentParameter<Value>.DateKind? {
        parameter.dateKind
    }
}

extension IntentParameter where Value.ValueType == Double {
    final public var controlStyle: IntentParameter<Value>.DoubleControlStyle? {
        setup.choices["controlStyle"] as? IntentParameter<Value>.DoubleControlStyle
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        controlStyle: _const IntentParameter<Value>.DoubleControlStyle = .stepper,
        inclusiveRange: _const IntentParameter<Value>.InclusiveRange<Value.ValueType>? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["controlStyle": controlStyle as Any, "inclusiveRange": inclusiveRange as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        controlStyle: _const IntentParameter<Value>.DoubleControlStyle = .stepper,
        inclusiveRange: _const IntentParameter<Value>.InclusiveRange<Value.ValueType>? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["controlStyle": controlStyle as Any, "inclusiveRange": inclusiveRange as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        controlStyle: _const IntentParameter<Value>.DoubleControlStyle = .stepper,
        inclusiveRange: _const IntentParameter<Value>.InclusiveRange<Value.ValueType>? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    ) where OptionsProvider : DynamicOptionsProvider, OptionsProvider.DefaultValue.ValueType == Double {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["controlStyle": controlStyle as Any, "inclusiveRange": inclusiveRange as Any],
                optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init<Spec, OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        controlStyle: _const IntentParameter<Value>.DoubleControlStyle = .stepper,
        inclusiveRange: _const IntentParameter<Value>.InclusiveRange<Value.ValueType>? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Double {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["controlStyle": controlStyle as Any, "inclusiveRange": inclusiveRange as Any],
                optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        controlStyle: _const IntentParameter<Value>.DoubleControlStyle = .stepper,
        inclusiveRange: _const IntentParameter<Value>.InclusiveRange<Value.ValueType>? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["controlStyle": controlStyle as Any, "inclusiveRange": inclusiveRange as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        controlStyle: _const IntentParameter<Value>.DoubleControlStyle = .stepper,
        inclusiveRange: _const IntentParameter<Value>.InclusiveRange<Value.ValueType>? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["controlStyle": controlStyle as Any, "inclusiveRange": inclusiveRange as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        description: LocalizedStringResource? = nil,
        controlStyle: _const IntentParameter<Value>.DoubleControlStyle = .stepper,
        inclusiveRange: _const IntentParameter<Value>.InclusiveRange<Value.ValueType>? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    ) where OptionsProvider : DynamicOptionsProvider, OptionsProvider.DefaultValue.ValueType == Double {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["controlStyle": controlStyle as Any, "inclusiveRange": inclusiveRange as Any],
                optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init<Spec, OptionsProvider>(
        description: LocalizedStringResource? = nil,
        controlStyle: _const IntentParameter<Value>.DoubleControlStyle = .stepper,
        inclusiveRange: _const IntentParameter<Value>.InclusiveRange<Value.ValueType>? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Double {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["controlStyle": controlStyle as Any, "inclusiveRange": inclusiveRange as Any],
                optionsProvider: optionsProvider),
            defaultValue: nil)
    }
}

extension IntentParameterContext where Value.ValueType == Double {
    public var controlStyle: IntentParameter<Value>.DoubleControlStyle? {
        parameter.controlStyle
    }

    public var inclusiveRange: IntentParameter<Value>.InclusiveRange<Double>? {
        parameter.setup.choices["inclusiveRange"] as? (lowerBound: Double, upperBound: Double)
    }
}

extension IntentParameter where Value.ValueType == Swift.Duration {
    public enum DurationUnit: String {
        case hours
        case microseconds
        case milliseconds
        case minutes
        case nanoseconds
        case picoseconds
        case seconds
    }

    final public var unit: IntentParameter<Value>.DurationUnit? {
        setup.choices["unit"] as? IntentParameter<Value>.DurationUnit
    }

    final public var defaultUnit: IntentParameter<Value>.DurationUnit? {
        setup.choices["defaultUnit"] as? IntentParameter<Value>.DurationUnit
    }
}


extension IntentParameter.DurationUnit: CaseIterable {}
