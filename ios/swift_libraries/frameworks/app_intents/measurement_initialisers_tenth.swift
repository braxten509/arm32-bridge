// The declarations that `@Parameter` uses for measured values with units (tenth part).
//
// Used by apps' intents. Made by `differences/programs/make_parameter_initialisers.py`.
// Uses `intent_parameter.swift`; every one of them only records what was declared.
//
// Main parts, in order: one extension per kind of value.

import Foundation

extension IntentParameter where Value.ValueType == Measurement<UnitFuelEfficiency> {
    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        unit: _const IntentParameter<Value>.FuelEfficiency, unitAdjustForLocale: _const Bool = false,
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitFuelEfficiency> {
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitFuelEfficiency> {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }
}

extension IntentParameter where Value.ValueType == Measurement<UnitIlluminance> {
    public enum Illuminance {
        case lux

        var foundation: UnitIlluminance {
            switch self {
            case .lux: .lux
            }
        }
    }

    final public var unit: IntentParameter<Value>.Illuminance? {
        setup.choices["unit"] as? IntentParameter<Value>.Illuminance
    }

    final public var defaultUnit: IntentParameter<Value>.Illuminance? {
        setup.choices["defaultUnit"] as? IntentParameter<Value>.Illuminance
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
        defaultUnit: _const IntentParameter<Value>.Illuminance? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitIlluminance.baseUnit())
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
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Illuminance,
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
        defaultUnit: _const IntentParameter<Value>.Illuminance? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitIlluminance.baseUnit())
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
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.Illuminance,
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitIlluminance> {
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitIlluminance> {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.Illuminance? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitIlluminance.baseUnit())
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
        unit: _const IntentParameter<Value>.Illuminance, unitAdjustForLocale: _const Bool = false,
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
        defaultUnit: _const IntentParameter<Value>.Illuminance? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitIlluminance.baseUnit())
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
        unit: _const IntentParameter<Value>.Illuminance, unitAdjustForLocale: _const Bool = false,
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitIlluminance> {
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitIlluminance> {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }
}

extension IntentParameter where Value.ValueType == Measurement<UnitInformationStorage> {
    public enum InformationStorage {
        case bits
        case bytes
        case exabits
        case exabytes
        case exbibits
        case exbibytes
        case gibibits
        case gibibytes
        case gigabits
        case gigabytes
        case kibibits
        case kibibytes
        case kilobits
        case kilobytes
        case mebibits
        case mebibytes
        case megabits
        case megabytes
        case nibbles
        case pebibits
        case pebibytes
        case petabits
        case petabytes
        case tebibits
        case tebibytes
        case terabits
        case terabytes
        case yobibits
        case yobibytes
        case yottabits
        case yottabytes
        case zebibits
        case zebibytes
        case zettabits
        case zettabytes

        var foundation: UnitInformationStorage {
            switch self {
            case .bits: .bits
            case .bytes: .bytes
            case .exabits: .exabits
            case .exabytes: .exabytes
            case .exbibits: .exbibits
            case .exbibytes: .exbibytes
            case .gibibits: .gibibits
            case .gibibytes: .gibibytes
            case .gigabits: .gigabits
            case .gigabytes: .gigabytes
            case .kibibits: .kibibits
            case .kibibytes: .kibibytes
            case .kilobits: .kilobits
            case .kilobytes: .kilobytes
            case .mebibits: .mebibits
            case .mebibytes: .mebibytes
            case .megabits: .megabits
            case .megabytes: .megabytes
            case .nibbles: .nibbles
            case .pebibits: .pebibits
            case .pebibytes: .pebibytes
            case .petabits: .petabits
            case .petabytes: .petabytes
            case .tebibits: .tebibits
            case .tebibytes: .tebibytes
            case .terabits: .terabits
            case .terabytes: .terabytes
            case .yobibits: .yobibits
            case .yobibytes: .yobibytes
            case .yottabits: .yottabits
            case .yottabytes: .yottabytes
            case .zebibits: .zebibits
            case .zebibytes: .zebibytes
            case .zettabits: .zettabits
            case .zettabytes: .zettabytes
            }
        }
    }

    final public var unit: IntentParameter<Value>.InformationStorage? {
        setup.choices["unit"] as? IntentParameter<Value>.InformationStorage
    }

    final public var defaultUnit: IntentParameter<Value>.InformationStorage? {
        setup.choices["defaultUnit"] as? IntentParameter<Value>.InformationStorage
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
        defaultUnit: _const IntentParameter<Value>.InformationStorage? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitInformationStorage.baseUnit())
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
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.InformationStorage,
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
        defaultUnit: _const IntentParameter<Value>.InformationStorage? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitInformationStorage.baseUnit())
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
        defaultValue: _const Double? = nil, unit: _const IntentParameter<Value>.InformationStorage,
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitInformationStorage> {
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
        OptionsProvider.DefaultValue.ValueType == Measurement<UnitInformationStorage> {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, defaultValue: _const Double? = nil,
        defaultUnit: _const IntentParameter<Value>.InformationStorage? = nil,
        defaultUnitAdjustForLocale: _const Bool = false, supportsNegativeNumbers: _const Bool = true,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        let measured = defaultValue.map {
            Measurement(value: $0, unit: defaultUnit?.foundation ?? UnitInformationStorage.baseUnit())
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


extension IntentParameter.Illuminance: CaseIterable {}
extension IntentParameter.InformationStorage: CaseIterable {}
