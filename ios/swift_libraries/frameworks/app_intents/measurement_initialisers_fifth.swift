// The declarations that `@Parameter` uses for measured values with units (fifth part).
//
// Used by apps' intents. Made by `differences/programs/make_parameter_initialisers.py`.
// Uses `intent_parameter.swift`; every one of them only records what was declared.
//
// Main parts, in order: one extension per kind of value.

import Foundation

extension IntentParameter where Value.ValueType == Measurement<UnitAcceleration> {
    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Acceleration? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitAcceleration.baseUnit())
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
        unit: _const IntentParameter<Value>.Acceleration, unitAdjustForLocale: _const Bool = false,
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitAcceleration> {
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitAcceleration> {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }
}

extension IntentParameter where Value.ValueType == Measurement<UnitAngle> {
    public enum Angle {
        case arcMinutes
        case arcSeconds
        case degrees
        case gradians
        case radians
        case revolutions

        var foundation: UnitAngle {
            switch self {
            case .arcMinutes: .arcMinutes
            case .arcSeconds: .arcSeconds
            case .degrees: .degrees
            case .gradians: .gradians
            case .radians: .radians
            case .revolutions: .revolutions
            }
        }
    }

    final public var unit: IntentParameter<Value>.Angle? {
        setup.choices["unit"] as? IntentParameter<Value>.Angle
    }

    final public var defaultUnit: IntentParameter<Value>.Angle? {
        setup.choices["defaultUnit"] as? IntentParameter<Value>.Angle
    }

    final public var unitAdjustForLocale: Bool? {
        setup.choices["unitAdjustForLocale"] as? Bool
    }

    final public var supportsNegativeNumbers: Bool? {
        setup.choices["supportsNegativeNumbers"] as? Bool
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        defaultValue: _const Double? = nil, defaultUnit: _const IntentParameter<Value>.Angle? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitAngle.baseUnit())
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
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Angle,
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
        defaultValue: _const Double? = nil, defaultUnit: _const IntentParameter<Value>.Angle? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitAngle.baseUnit())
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
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Angle,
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitAngle> {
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitAngle> {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Angle? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitAngle.baseUnit())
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
        unit: _const IntentParameter<Value>.Angle, unitAdjustForLocale: _const Bool = false,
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
        defaultUnit: _const IntentParameter<Value>.Angle? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitAngle.baseUnit())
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
        unit: _const IntentParameter<Value>.Angle, unitAdjustForLocale: _const Bool = false,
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitAngle> {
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitAngle> {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }
}

extension IntentParameter where Value.ValueType == Measurement<UnitArea> {
    public enum Area {
        case acres
        case ares
        case hectares
        case squareCentimeters
        case squareFeet
        case squareInches
        case squareKilometers
        case squareMegameters
        case squareMeters
        case squareMicrometers
        case squareMiles
        case squareMillimeters
        case squareNanometers
        case squareYards

        var foundation: UnitArea {
            switch self {
            case .acres: .acres
            case .ares: .ares
            case .hectares: .hectares
            case .squareCentimeters: .squareCentimeters
            case .squareFeet: .squareFeet
            case .squareInches: .squareInches
            case .squareKilometers: .squareKilometers
            case .squareMegameters: .squareMegameters
            case .squareMeters: .squareMeters
            case .squareMicrometers: .squareMicrometers
            case .squareMiles: .squareMiles
            case .squareMillimeters: .squareMillimeters
            case .squareNanometers: .squareNanometers
            case .squareYards: .squareYards
            }
        }
    }

    final public var unit: IntentParameter<Value>.Area? {
        setup.choices["unit"] as? IntentParameter<Value>.Area
    }

    final public var defaultUnit: IntentParameter<Value>.Area? {
        setup.choices["defaultUnit"] as? IntentParameter<Value>.Area
    }

    final public var unitAdjustForLocale: Bool? {
        setup.choices["unitAdjustForLocale"] as? Bool
    }

    final public var supportsNegativeNumbers: Bool? {
        setup.choices["supportsNegativeNumbers"] as? Bool
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        defaultValue: _const Double? = nil, defaultUnit: _const IntentParameter<Value>.Area? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitArea.baseUnit())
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
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Area,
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
        defaultValue: _const Double? = nil, defaultUnit: _const IntentParameter<Value>.Area? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitArea.baseUnit())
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
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Area,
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitArea> {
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitArea> {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Area? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitArea.baseUnit())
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
        unit: _const IntentParameter<Value>.Area, unitAdjustForLocale: _const Bool = false,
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
}


extension IntentParameter.Angle: CaseIterable {}
extension IntentParameter.Area: CaseIterable {}
