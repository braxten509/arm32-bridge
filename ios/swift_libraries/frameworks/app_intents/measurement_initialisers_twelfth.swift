// The declarations that `@Parameter` uses for measured values with units (twelfth part).
//
// Used by apps' intents. Made by `differences/programs/make_parameter_initialisers.py`.
// Uses `intent_parameter.swift`; every one of them only records what was declared.
//
// Main parts, in order: one extension per kind of value.

import Foundation

extension IntentParameter where Value.ValueType == Measurement<UnitPressure> {
    public convenience init(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Pressure? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitPressure.baseUnit())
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
        unit: _const IntentParameter<Value>.Pressure, unitAdjustForLocale: _const Bool = false,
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
        defaultUnit: _const IntentParameter<Value>.Pressure? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitPressure.baseUnit())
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
        unit: _const IntentParameter<Value>.Pressure, unitAdjustForLocale: _const Bool = false,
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitPressure> {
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitPressure> {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitAcceleration> {
    public var unit: IntentParameter<Measurement<UnitAcceleration>>.Acceleration? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitAcceleration>>.Acceleration? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitAngle> {
    public var unit: IntentParameter<Measurement<UnitAngle>>.Angle? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitAngle>>.Angle? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitArea> {
    public var unit: IntentParameter<Measurement<UnitArea>>.Area? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitArea>>.Area? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitConcentrationMass> {
    public var unit: IntentParameter<Measurement<UnitConcentrationMass>>.ConcentrationMass? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitConcentrationMass>>.ConcentrationMass? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitDispersion> {
    public var unit: IntentParameter<Measurement<UnitDispersion>>.Dispersion? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitDispersion>>.Dispersion? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitDuration> {
    public var unit: IntentParameter<Measurement<UnitDuration>>.Duration? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitDuration>>.Duration? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitElectricCharge> {
    public var unit: IntentParameter<Measurement<UnitElectricCharge>>.ElectricCharge? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitElectricCharge>>.ElectricCharge? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitElectricCurrent> {
    public var unit: IntentParameter<Measurement<UnitElectricCurrent>>.ElectricCurrent? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitElectricCurrent>>.ElectricCurrent? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitElectricPotentialDifference> {
    public var unit: IntentParameter<Measurement<UnitElectricPotentialDifference>>.ElectricPotentialDifference? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitElectricPotentialDifference>>.ElectricPotentialDifference? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitElectricResistance> {
    public var unit: IntentParameter<Measurement<UnitElectricResistance>>.ElectricResistance? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitElectricResistance>>.ElectricResistance? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitEnergy> {
    public var unit: IntentParameter<Measurement<UnitEnergy>>.Energy? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitEnergy>>.Energy? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitFrequency> {
    public var unit: IntentParameter<Measurement<UnitFrequency>>.Frequency? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitFrequency>>.Frequency? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitFuelEfficiency> {
    public var unit: IntentParameter<Measurement<UnitFuelEfficiency>>.FuelEfficiency? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitFuelEfficiency>>.FuelEfficiency? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitIlluminance> {
    public var unit: IntentParameter<Measurement<UnitIlluminance>>.Illuminance? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitIlluminance>>.Illuminance? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitInformationStorage> {
    public var unit: IntentParameter<Measurement<UnitInformationStorage>>.InformationStorage? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitInformationStorage>>.InformationStorage? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitLength> {
    public var unit: IntentParameter<Measurement<UnitLength>>.Length? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitLength>>.Length? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitMass> {
    public var unit: IntentParameter<Measurement<UnitMass>>.Mass? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitMass>>.Mass? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitPower> {
    public var unit: IntentParameter<Measurement<UnitPower>>.Power? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitPower>>.Power? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitPressure> {
    public var unit: IntentParameter<Measurement<UnitPressure>>.Pressure? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitPressure>>.Pressure? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitSpeed> {
    public var unit: IntentParameter<Measurement<UnitSpeed>>.Speed? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitSpeed>>.Speed? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitTemperature> {
    public var unit: IntentParameter<Measurement<UnitTemperature>>.Temperature? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitTemperature>>.Temperature? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}

extension IntentParameterContext where Value.ValueType == Measurement<UnitVolume> {
    public var unit: IntentParameter<Measurement<UnitVolume>>.Volume? {
        sameCase(parameter.unit)
    }

    public var defaultUnit: IntentParameter<Measurement<UnitVolume>>.Volume? {
        sameCase(parameter.defaultUnit)
    }

    public var unitAdjustForLocale: Bool? {
        parameter.unitAdjustForLocale
    }

    public var supportsNegativeNumbers: Bool? {
        parameter.supportsNegativeNumbers
    }
}
