// The declarations that `@Parameter` uses for measured values with units (third part).
//
// Used by apps' intents. Made by `differences/programs/make_parameter_initialisers.py`.
// Uses `intent_parameter.swift`; every one of them only records what was declared.
//
// Main parts, in order: one extension per kind of value.

import Foundation

extension IntentParameter where Value.ValueType == Measurement<UnitMass> {
    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        unit: _const IntentParameter<Value>.Mass, unitAdjustForLocale: _const Bool = false,
        supportsNegativeNumbers: _const Bool = true, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: unit.foundation)
        }
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "unit": unit as Any, "unitAdjustForLocale": unitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init<OptionsProvider>(
        description: LocalizedStringResource? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitMass> {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init<Spec, OptionsProvider>(
        description: LocalizedStringResource? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec,
        optionsProvider: OptionsProvider
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitMass> {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }
}

extension IntentParameter where Value.ValueType == Measurement<UnitSpeed> {
    public enum Speed {
        case kilometersPerHour
        case knots
        case metersPerSecond
        case milesPerHour

        var foundation: UnitSpeed {
            switch self {
            case .kilometersPerHour: .kilometersPerHour
            case .knots: .knots
            case .metersPerSecond: .metersPerSecond
            case .milesPerHour: .milesPerHour
            }
        }
    }

    final public var unit: IntentParameter<Value>.Speed? {
        setup.choices["unit"] as? IntentParameter<Value>.Speed
    }

    final public var defaultUnit: IntentParameter<Value>.Speed? {
        setup.choices["defaultUnit"] as? IntentParameter<Value>.Speed
    }

    final public var unitAdjustForLocale: Bool? {
        setup.choices["unitAdjustForLocale"] as? Bool
    }

    final public var supportsNegativeNumbers: Bool? {
        setup.choices["supportsNegativeNumbers"] as? Bool
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        defaultValue: _const Double? = nil, defaultUnit: _const IntentParameter<Value>.Speed? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitSpeed.baseUnit())
        }
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "defaultUnit": defaultUnit as Any, "unitAdjustForLocale": defaultUnitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Speed,
        unitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: unit.foundation)
        }
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "unit": unit as Any, "unitAdjustForLocale": unitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        defaultValue: _const Double? = nil, defaultUnit: _const IntentParameter<Value>.Speed? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitSpeed.baseUnit())
        }
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "defaultUnit": defaultUnit as Any, "unitAdjustForLocale": defaultUnitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Speed,
        unitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: unit.foundation)
        }
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "unit": unit as Any, "unitAdjustForLocale": unitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitSpeed> {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init<Spec, OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec,
        optionsProvider: OptionsProvider
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitSpeed> {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Speed? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitSpeed.baseUnit())
        }
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "defaultUnit": defaultUnit as Any, "unitAdjustForLocale": defaultUnitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        unit: _const IntentParameter<Value>.Speed, unitAdjustForLocale: _const Bool = false,
        supportsNegativeNumbers: _const Bool = true, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: unit.foundation)
        }
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "unit": unit as Any, "unitAdjustForLocale": unitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Speed? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitSpeed.baseUnit())
        }
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "defaultUnit": defaultUnit as Any, "unitAdjustForLocale": defaultUnitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        unit: _const IntentParameter<Value>.Speed, unitAdjustForLocale: _const Bool = false,
        supportsNegativeNumbers: _const Bool = true, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: unit.foundation)
        }
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "unit": unit as Any, "unitAdjustForLocale": unitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init<OptionsProvider>(
        description: LocalizedStringResource? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitSpeed> {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init<Spec, OptionsProvider>(
        description: LocalizedStringResource? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec,
        optionsProvider: OptionsProvider
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitSpeed> {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }
}

extension IntentParameter where Value.ValueType == Measurement<UnitTemperature> {
    public enum Temperature {
        case celsius
        case fahrenheit
        case kelvin

        var foundation: UnitTemperature {
            switch self {
            case .celsius: .celsius
            case .fahrenheit: .fahrenheit
            case .kelvin: .kelvin
            }
        }
    }

    final public var unit: IntentParameter<Value>.Temperature? {
        setup.choices["unit"] as? IntentParameter<Value>.Temperature
    }

    final public var defaultUnit: IntentParameter<Value>.Temperature? {
        setup.choices["defaultUnit"] as? IntentParameter<Value>.Temperature
    }

    final public var unitAdjustForLocale: Bool? {
        setup.choices["unitAdjustForLocale"] as? Bool
    }

    final public var supportsNegativeNumbers: Bool? {
        setup.choices["supportsNegativeNumbers"] as? Bool
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Temperature? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitTemperature.baseUnit())
        }
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "defaultUnit": defaultUnit as Any, "unitAdjustForLocale": defaultUnitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Temperature,
        unitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: unit.foundation)
        }
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "unit": unit as Any, "unitAdjustForLocale": unitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Temperature? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitTemperature.baseUnit())
        }
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "defaultUnit": defaultUnit as Any, "unitAdjustForLocale": defaultUnitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Temperature,
        unitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: unit.foundation)
        }
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "unit": unit as Any, "unitAdjustForLocale": unitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitTemperature> {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init<Spec, OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec,
        optionsProvider: OptionsProvider
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitTemperature> {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Temperature? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitTemperature.baseUnit())
        }
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "defaultUnit": defaultUnit as Any, "unitAdjustForLocale": defaultUnitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        unit: _const IntentParameter<Value>.Temperature, unitAdjustForLocale: _const Bool = false,
        supportsNegativeNumbers: _const Bool = true, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: unit.foundation)
        }
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "unit": unit as Any, "unitAdjustForLocale": unitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Temperature? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitTemperature.baseUnit())
        }
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "defaultUnit": defaultUnit as Any, "unitAdjustForLocale": defaultUnitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        unit: _const IntentParameter<Value>.Temperature, unitAdjustForLocale: _const Bool = false,
        supportsNegativeNumbers: _const Bool = true, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: unit.foundation)
        }
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: [
                    "unit": unit as Any, "unitAdjustForLocale": unitAdjustForLocale as Any,
                    "supportsNegativeNumbers": supportsNegativeNumbers as Any]),
            defaultValue: measured as? Value.UnwrappedType)
    }
}


extension IntentParameter.Speed: CaseIterable {}
extension IntentParameter.Temperature: CaseIterable {}
