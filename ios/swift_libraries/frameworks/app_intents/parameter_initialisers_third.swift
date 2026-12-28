// The declarations that `@Parameter` uses for one kind of value or another (third part).
//
// Used by apps' intents. Made by `differences/programs/make_parameter_initialisers.py`.
// Uses `intent_parameter.swift`; every one of them only records what was declared.
//
// Main parts, in order: one extension per kind of value.

import CoreLocation
import CoreSpotlight
import Foundation
import UniformTypeIdentifiers

extension IntentParameter where Value.ValueType : AppUnionValue {
    final public var value: IntentParameter<Value>.AppUnionValueComponent {
        .value
    }
}

extension IntentParameter {
    public enum PlacemarkDisplayStyle {
        case name
        case address
        case city
    }

    public enum DateKind {
        case date
        case time
        case dateTime
    }

    public enum DoubleControlStyle {
        case stepper
        case field
        case slider
    }

    public enum IntControlStyle {
        case stepper
        case field
    }

    public convenience init<Entity>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, requestValueDialog: IntentDialog? = nil,
        requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: defaultValue)
    }

    public convenience init<Entity>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) where Entity : AppEntity, Value.ValueType == EntityCollectionSearchCriteria<Entity> {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: nil)
    }

    public convenience init<Entity>(
        description: LocalizedStringResource? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) where Entity : AppEntity, Value.ValueType == EntityCollectionSearchCriteria<Entity> {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: nil)
    }
}

extension IntentParameter where Value.ValueType : _IntentValueRepresentable {
    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: nil)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: nil)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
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
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: nil)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: nil)
    }

    public convenience init<OptionsProvider>(
        description: LocalizedStringResource? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init<Spec, OptionsProvider>(
        description: LocalizedStringResource? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Spec, OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Spec, OptionsProvider>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }
}

extension IntentParameter where Value.UnwrappedType : Collection, Value.ValueType : _IntentValueRepresentable {
    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, size: IntentCollectionSize,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        size: IntentCollectionSize, inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any]),
            defaultValue: defaultValue)
    }
}

extension IntentParameter where Value.ValueType : _SystemIntentValue {
    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Spec, OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Spec, OptionsProvider>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }
}

extension IntentParameter where Value.UnwrappedType : Collection, Value.ValueType : _SystemIntentValue {
    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, size: IntentCollectionSize,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        size: IntentCollectionSize, inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any]),
            defaultValue: defaultValue)
    }
}

extension IntentParameter where Value.ValueType == AttributedString {
    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior),
            defaultValue: defaultValue)
    }
}
