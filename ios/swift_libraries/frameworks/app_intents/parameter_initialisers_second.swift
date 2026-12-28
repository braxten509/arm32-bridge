// The declarations that `@Parameter` uses for one kind of value or another (second part).
//
// Used by apps' intents. Made by `differences/programs/make_parameter_initialisers.py`.
// Uses `intent_parameter.swift`; every one of them only records what was declared.
//
// Main parts, in order: one extension per kind of value.

import CoreLocation
import CoreSpotlight
import Foundation
import UniformTypeIdentifiers

extension IntentParameter where Value.UnwrappedType : Collection, Value.ValueType : AppEntity {
    public convenience init<Query>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default, query: Query
    ) where Query : EntityQuery, Value.ValueType == Query.Entity {
        self.init(
            setup: ParameterSetup(
                description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any], optionsProvider: query),
            defaultValue: defaultValue)
    }

    @_disfavoredOverload
    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil, size: IntentCollectionSize,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any]),
            defaultValue: defaultValue)
    }

    @_disfavoredOverload
    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any]),
            defaultValue: defaultValue)
    }

    @_disfavoredOverload
    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil, size: IntentCollectionSize,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any]),
            defaultValue: defaultValue)
    }

    @_disfavoredOverload
    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any]),
            defaultValue: defaultValue)
    }

    @_disfavoredOverload
    public convenience init<Query>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil, size: IntentCollectionSize,
        inputConnectionBehavior: _const InputConnectionBehavior = .default, query: Query
    ) where Query : EntityQuery, Value.ValueType == Query.Entity {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any], optionsProvider: query),
            defaultValue: defaultValue)
    }

    @_disfavoredOverload
    public convenience init<Query>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default, query: Query
    ) where Query : EntityQuery, Value.ValueType == Query.Entity {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["size": size as Any], optionsProvider: query),
            defaultValue: defaultValue)
    }
}

extension IntentParameter where Value.ValueType : FileEntity {
    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, supportedContentTypes: [UTType]? = nil,
        requestValueDialog: IntentDialog? = nil, requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any]),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        supportedContentTypes: [UTType]? = nil, requestValueDialog: IntentDialog? = nil,
        requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, supportedContentTypes: [UTType]? = nil,
        requestValueDialog: IntentDialog? = nil, requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        supportedContentTypes: [UTType]? = nil, requestValueDialog: IntentDialog? = nil,
        requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, supportedContentTypes: [UTType]? = nil,
        requestValueDialog: IntentDialog? = nil, requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any], optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        supportedContentTypes: [UTType]? = nil, requestValueDialog: IntentDialog? = nil,
        requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any], optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Spec, OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, supportedContentTypes: [UTType]? = nil,
        requestValueDialog: IntentDialog? = nil, requestDisambiguationDialog: IntentDialog? = nil,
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
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any], optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Spec, OptionsProvider>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        supportedContentTypes: [UTType]? = nil, requestValueDialog: IntentDialog? = nil,
        requestDisambiguationDialog: IntentDialog? = nil,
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
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any], optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Query>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, supportedContentTypes: [UTType]? = nil,
        requestValueDialog: IntentDialog? = nil, requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default, query: Query
    ) where Query : EntityQuery, Value.ValueType == Query.Entity {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any], optionsProvider: query),
            defaultValue: defaultValue)
    }

    public convenience init<Query>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        supportedContentTypes: [UTType]? = nil, requestValueDialog: IntentDialog? = nil,
        requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default, query: Query
    ) where Query : EntityQuery, Value.ValueType == Query.Entity {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any], optionsProvider: query),
            defaultValue: defaultValue)
    }
}

extension IntentParameter where Value.UnwrappedType : Collection, Value.ValueType : FileEntity {
    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, supportedContentTypes: [UTType]? = nil,
        size: IntentCollectionSize, inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any, "size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, supportedContentTypes: [UTType]? = nil,
        size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any, "size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        supportedContentTypes: [UTType]? = nil, size: IntentCollectionSize,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any, "size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        supportedContentTypes: [UTType]? = nil, size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any, "size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, supportedContentTypes: [UTType]? = nil,
        size: IntentCollectionSize, inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any, "size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, supportedContentTypes: [UTType]? = nil,
        size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any, "size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        supportedContentTypes: [UTType]? = nil, size: IntentCollectionSize,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any, "size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        supportedContentTypes: [UTType]? = nil, size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any, "size": size as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Query>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, supportedContentTypes: [UTType]? = nil,
        size: IntentCollectionSize, inputConnectionBehavior: _const InputConnectionBehavior = .default,
        query: Query
    ) where Query : EntityQuery, Value.ValueType == Query.Entity {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any, "size": size as Any],
                optionsProvider: query),
            defaultValue: defaultValue)
    }

    public convenience init<Query>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil, supportedContentTypes: [UTType]? = nil,
        size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default, query: Query
    ) where Query : EntityQuery, Value.ValueType == Query.Entity {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any, "size": size as Any],
                optionsProvider: query),
            defaultValue: defaultValue)
    }

    public convenience init<Query>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        supportedContentTypes: [UTType]? = nil, size: IntentCollectionSize,
        inputConnectionBehavior: _const InputConnectionBehavior = .default, query: Query
    ) where Query : EntityQuery, Value.ValueType == Query.Entity {
        self.init(
            setup: ParameterSetup(
                description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any, "size": size as Any],
                optionsProvider: query),
            defaultValue: defaultValue)
    }

    public convenience init<Query>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        supportedContentTypes: [UTType]? = nil, size: [IntentWidgetFamily : IntentCollectionSize],
        inputConnectionBehavior: _const InputConnectionBehavior = .default, query: Query
    ) where Query : EntityQuery, Value.ValueType == Query.Entity {
        self.init(
            setup: ParameterSetup(
                description: description, inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedContentTypes": supportedContentTypes as Any, "size": size as Any],
                optionsProvider: query),
            defaultValue: defaultValue)
    }
}

extension IntentParameter where Value.ValueType : AppEnum {
    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil, requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        supportedValues: [Value.ValueType] = Array(Value.ValueType.allCases)
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedValues": supportedValues as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil, requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        supportedValues: [Value.ValueType] = Array(Value.ValueType.allCases),
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedValues": supportedValues as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil, requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        supportedValues: [Value.ValueType] = Array(Value.ValueType.allCases),
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedValues": supportedValues as Any], optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil, requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        supportedValues: [Value.ValueType] = Array(Value.ValueType.allCases)
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedValues": supportedValues as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil, requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        supportedValues: [Value.ValueType] = Array(Value.ValueType.allCases),
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedValues": supportedValues as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        requestValueDialog: IntentDialog? = nil, requestDisambiguationDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        supportedValues: [Value.ValueType] = Array(Value.ValueType.allCases),
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        Value.ValueType == OptionsProvider.DefaultValue.ValueType {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                requestDisambiguationDialog: requestDisambiguationDialog,
                inputConnectionBehavior: inputConnectionBehavior,
                choices: ["supportedValues": supportedValues as Any], optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }
}

extension IntentParameter where Value.ValueType : AppUnionValue {
    public enum AppUnionValueComponent {
        case type
        case value
    }

    final public var type: IntentParameter<Value>.AppUnionValueComponent {
        .type
    }
}
