// The declarations that `@Parameter` uses for one kind of value or another (fourth part).
//
// Used by apps' intents. Made by `differences/programs/make_parameter_initialisers.py`.
// Uses `intent_parameter.swift`; every one of them only records what was declared.
//
// Main parts, in order: one extension per kind of value.

import CoreLocation
import CoreSpotlight
import Foundation
import UniformTypeIdentifiers

extension IntentParameter where Value.ValueType == AttributedString {
    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == AttributedString {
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
        OptionsProvider.DefaultValue.ValueType == AttributedString {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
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
        description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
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
        description: LocalizedStringResource? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == AttributedString {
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
        OptionsProvider.DefaultValue.ValueType == AttributedString {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, optionsProvider: optionsProvider),
            defaultValue: nil)
    }
}

extension IntentParameter where Value.ValueType == Bool {
    final public var displayName: Bool.IntentDisplayName? {
        setup.choices["displayName"] as? Bool.IntentDisplayName
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        displayName: Bool.IntentDisplayName? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayName": displayName as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        displayName: Bool.IntentDisplayName? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayName": displayName as Any]),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        displayName: Bool.IntentDisplayName? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayName": displayName as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil,
        default defaultValue: _const Value.UnwrappedType? = nil,
        displayName: Bool.IntentDisplayName? = nil, requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayName": displayName as Any]),
            defaultValue: defaultValue)
    }
}

extension IntentParameterContext where Value.ValueType == Bool {
    public var displayName: Bool.IntentDisplayName? {
        parameter.displayName
    }
}

extension IntentParameter where Value.ValueType == CLPlacemark {
    final public var displayStyle: IntentParameter<Value>.PlacemarkDisplayStyle? {
        setup.choices["displayStyle"] as? IntentParameter<Value>.PlacemarkDisplayStyle
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        displayStyle: _const IntentParameter<Value>.PlacemarkDisplayStyle = .name,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayStyle": displayStyle as Any]),
            defaultValue: nil)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        displayStyle: _const IntentParameter<Value>.PlacemarkDisplayStyle = .name,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayStyle": displayStyle as Any]),
            defaultValue: nil)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        displayStyle: _const IntentParameter<Value>.PlacemarkDisplayStyle = .name,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == CLPlacemark {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayStyle": displayStyle as Any],
                optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init<Spec, OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        displayStyle: _const IntentParameter<Value>.PlacemarkDisplayStyle = .name,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == CLPlacemark {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayStyle": displayStyle as Any],
                optionsProvider: optionsProvider),
            defaultValue: nil)
    }

    public convenience init(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        displayStyle: _const IntentParameter<Value>.PlacemarkDisplayStyle = .name,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayStyle": displayStyle as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        displayStyle: _const IntentParameter<Value>.PlacemarkDisplayStyle = .name,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayStyle": displayStyle as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        displayStyle: _const IntentParameter<Value>.PlacemarkDisplayStyle = .name,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == CLPlacemark {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayStyle": displayStyle as Any],
                optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Spec, OptionsProvider>(
        title: LocalizedStringResource, description: LocalizedStringResource? = nil,
        default defaultValue: Value.UnwrappedType? = nil,
        displayStyle: _const IntentParameter<Value>.PlacemarkDisplayStyle = .name,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == CLPlacemark {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayStyle": displayStyle as Any],
                optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        displayStyle: _const IntentParameter<Value>.PlacemarkDisplayStyle = .name,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default
    ) {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayStyle": displayStyle as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<Spec>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        displayStyle: _const IntentParameter<Value>.PlacemarkDisplayStyle = .name,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    ) where Spec : ResolverSpecification {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayStyle": displayStyle as Any]),
            defaultValue: defaultValue)
    }

    public convenience init<OptionsProvider>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        displayStyle: _const IntentParameter<Value>.PlacemarkDisplayStyle = .name,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider
    )
    where OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == CLPlacemark {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayStyle": displayStyle as Any],
                optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }

    public convenience init<Spec, OptionsProvider>(
        description: LocalizedStringResource? = nil, default defaultValue: Value.UnwrappedType? = nil,
        displayStyle: _const IntentParameter<Value>.PlacemarkDisplayStyle = .name,
        requestValueDialog: IntentDialog? = nil,
        inputConnectionBehavior: _const InputConnectionBehavior = .default,
        optionsProvider: OptionsProvider,
        @ResolverSpecificationBuilder<Value.UnwrappedType> resolvers: @escaping () -> Spec
    )
    where Spec : ResolverSpecification,
        OptionsProvider : DynamicOptionsProvider,
        OptionsProvider.DefaultValue.ValueType == CLPlacemark {
        self.init(
            setup: ParameterSetup(
                description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["displayStyle": displayStyle as Any],
                optionsProvider: optionsProvider),
            defaultValue: defaultValue)
    }
}

extension IntentParameterContext where Value.ValueType == CLPlacemark {
    public var displayStyle: IntentParameter<Value>.PlacemarkDisplayStyle? {
        parameter.displayStyle
    }
}

extension IntentParameter where Value.ValueType : Decodable, Value.ValueType : Encodable {
    @_disfavoredOverload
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

    @_disfavoredOverload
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

    @_disfavoredOverload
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

    @_disfavoredOverload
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

    @_disfavoredOverload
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

    @_disfavoredOverload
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

    @_disfavoredOverload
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

    @_disfavoredOverload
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

extension IntentParameter where Value.ValueType == Date {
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
    ) where OptionsProvider : DynamicOptionsProvider, OptionsProvider.DefaultValue.ValueType == Date {
        self.init(
            setup: ParameterSetup(
                title: title, description: description, requestValueDialog: requestValueDialog,
                inputConnectionBehavior: inputConnectionBehavior, choices: ["kind": kind as Any],
                optionsProvider: optionsProvider),
            defaultValue: nil)
    }
}
