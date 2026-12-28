// The declarations that `@Parameter` uses for measured values with units (second part).
//
// Used by apps' intents. Made by `differences/programs/make_parameter_initialisers.py`.
// Uses `intent_parameter.swift`; every one of them only records what was declared.
//
// Main parts, in order: one extension per kind of value.

import Foundation

extension IntentParameter where Value.ValueType == Measurement<UnitLength> {
    public enum Length {
        case astronomicalUnits
        case centimeters
        case decameters
        case decimeters
        case fathoms
        case feet
        case furlongs
        case hectometers
        case inches
        case kilometers
        case lightyears
        case megameters
        case meters
        case micrometers
        case miles
        case millimeters
        case nanometers
        case nauticalMiles
        case parsecs
        case picometers
        case scandinavianMiles
        case yards

        var foundation: UnitLength {
            switch self {
            case .astronomicalUnits: .astronomicalUnits
            case .centimeters: .centimeters
            case .decameters: .decameters
            case .decimeters: .decimeters
            case .fathoms: .fathoms
            case .feet: .feet
            case .furlongs: .furlongs
            case .hectometers: .hectometers
            case .inches: .inches
            case .kilometers: .kilometers
            case .lightyears: .lightyears
            case .megameters: .megameters
            case .meters: .meters
            case .micrometers: .micrometers
            case .miles: .miles
            case .millimeters: .millimeters
            case .nanometers: .nanometers
            case .nauticalMiles: .nauticalMiles
            case .parsecs: .parsecs
            case .picometers: .picometers
            case .scandinavianMiles: .scandinavianMiles
            case .yards: .yards
            }
        }
    }

    final public var unit: IntentParameter<Value>.Length? {
        setup.choices["unit"] as? IntentParameter<Value>.Length
    }

    final public var defaultUnit: IntentParameter<Value>.Length? {
        setup.choices["defaultUnit"] as? IntentParameter<Value>.Length
    }

    final public var unitAdjustForLocale: Bool? {
        setup.choices["unitAdjustForLocale"] as? Bool
    }

    final public var supportsNegativeNumbers: Bool? {
        setup.choices["supportsNegativeNumbers"] as? Bool
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        defaultValue: _const Double? = nil, defaultUnit: _const IntentParameter<Value>.Length? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitLength.baseUnit())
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
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Length,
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
        defaultValue: _const Double? = nil, defaultUnit: _const IntentParameter<Value>.Length? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitLength.baseUnit())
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
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Length,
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitLength> {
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitLength> {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Length? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitLength.baseUnit())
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
        unit: _const IntentParameter<Value>.Length, unitAdjustForLocale: _const Bool = false,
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
        defaultUnit: _const IntentParameter<Value>.Length? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitLength.baseUnit())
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
        unit: _const IntentParameter<Value>.Length, unitAdjustForLocale: _const Bool = false,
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitLength> {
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitLength> {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }
}

extension IntentParameter where Value.ValueType == Measurement<UnitMass> {
    public enum Mass {
        case carats
        case centigrams
        case decigrams
        case grams
        case kilograms
        case metricTons
        case micrograms
        case milligrams
        case nanograms
        case ounces
        case ouncesTroy
        case picograms
        case pounds
        case shortTons
        case slugs
        case stones

        var foundation: UnitMass {
            switch self {
            case .carats: .carats
            case .centigrams: .centigrams
            case .decigrams: .decigrams
            case .grams: .grams
            case .kilograms: .kilograms
            case .metricTons: .metricTons
            case .micrograms: .micrograms
            case .milligrams: .milligrams
            case .nanograms: .nanograms
            case .ounces: .ounces
            case .ouncesTroy: .ouncesTroy
            case .picograms: .picograms
            case .pounds: .pounds
            case .shortTons: .shortTons
            case .slugs: .slugs
            case .stones: .stones
            }
        }
    }

    final public var unit: IntentParameter<Value>.Mass? {
        setup.choices["unit"] as? IntentParameter<Value>.Mass
    }

    final public var defaultUnit: IntentParameter<Value>.Mass? {
        setup.choices["defaultUnit"] as? IntentParameter<Value>.Mass
    }

    final public var unitAdjustForLocale: Bool? {
        setup.choices["unitAdjustForLocale"] as? Bool
    }

    final public var supportsNegativeNumbers: Bool? {
        setup.choices["supportsNegativeNumbers"] as? Bool
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        defaultValue: _const Double? = nil, defaultUnit: _const IntentParameter<Value>.Mass? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitMass.baseUnit())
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
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Mass,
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
        defaultValue: _const Double? = nil, defaultUnit: _const IntentParameter<Value>.Mass? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitMass.baseUnit())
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
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Mass,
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitMass> {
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitMass> {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Mass? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitMass.baseUnit())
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
        unit: _const IntentParameter<Value>.Mass, unitAdjustForLocale: _const Bool = false,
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
        defaultUnit: _const IntentParameter<Value>.Mass? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitMass.baseUnit())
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
}


extension IntentParameter.Length: CaseIterable {}
extension IntentParameter.Mass: CaseIterable {}
