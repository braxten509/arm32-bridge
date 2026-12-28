// How a shortcut with a choosable value would be titled and listed in the Shortcuts app.
//
// Used by `AppShortcut(… parameterPresentation:)`.
// Uses `app_shortcuts.swift` and `shortcut_options.swift`. This phone has no Shortcuts app to show them.
//
// Main parts, in order: the presentation, its summary and title, then the shortcut that takes one.

import Foundation

public struct AppShortcutParameterPresentation<Intent, Value, Parameter, ParameterKeyPath>
where
    Intent: AppIntent, Value: _IntentValue, Value: Sendable, Parameter: IntentParameter<Value>,
    ParameterKeyPath: KeyPath<Intent, Parameter>
{
    let keyPath: ParameterKeyPath
    let collections: [any AppShortcutOptionsCollectionProtocol]

    public init<Lists: AppShortcutOptionsCollectionSpecification<Value.UnwrappedType>>(
        for keyPath: ParameterKeyPath,
        summary: AppShortcutParameterPresentationSummary<Intent, Value, Parameter, ParameterKeyPath>,
        @AppShortcutOptionsCollectionSpecificationBuilder<Value.UnwrappedType> optionsCollections: () -> Lists
    ) {
        self.keyPath = keyPath
        collections = Array(optionsCollections())
    }
}

public struct AppShortcutParameterPresentationSummary<Intent, Value, Parameter, ParameterKeyPath>
where
    Intent: AppIntent, Value: _IntentValue, Value: Sendable, Parameter: IntentParameter<Value>,
    ParameterKeyPath: KeyPath<Intent, Parameter>
{
    let text: String

    public init(
        _ summaryString: AppShortcutParameterPresentationSummaryString<Intent, Value, Parameter, ParameterKeyPath>,
        table: StaticString? = nil
    ) {
        text = summaryString.text
    }
}

public struct AppShortcutParameterPresentationSummaryString<Intent, Value, Parameter, ParameterKeyPath>:
    ExpressibleByStringInterpolation
where
    Intent: AppIntent, Value: _IntentValue, Value: Sendable, Parameter: IntentParameter<Value>,
    ParameterKeyPath: KeyPath<Intent, Parameter>
{
    let text: String

    public init(_ value: String) { text = value }

    public init(stringLiteral value: String) { text = value }

    public init(
        stringInterpolation: AppShortcutParameterPresentationSummaryString<
            Intent, Value, Parameter, ParameterKeyPath
        >.StringInterpolation
    ) {
        text = stringInterpolation.text
    }

    public struct StringInterpolation: StringInterpolationProtocol {
        public typealias StringLiteralType = String

        var text = ""

        public init(literalCapacity: Int, interpolationCount: Int) {}

        public mutating func appendLiteral(_ literal: String) { text += literal }

        public mutating func appendInterpolation(_ subject: ParameterKeyPath) { text += "${}" }
    }
}

public struct AppShortcutParameterPresentationTitle<Intent, Value, Parameter, ParameterKeyPath>
where
    Intent: AppIntent, Value: _IntentValue, Value: Sendable, Parameter: IntentParameter<Value>,
    ParameterKeyPath: KeyPath<Intent, Parameter>
{
    let specific: String
    let generic: String

    public init(
        specific: AppShortcutParameterPresentationTitleString<Intent, Value, Parameter, ParameterKeyPath>,
        generic: StaticString, table: StaticString? = nil
    ) {
        self.specific = specific.text
        self.generic = "\(generic)"
    }
}

public struct AppShortcutParameterPresentationTitleString<Intent, Value, Parameter, ParameterKeyPath>:
    ExpressibleByStringInterpolation
where
    Intent: AppIntent, Value: _IntentValue, Value: Sendable, Parameter: IntentParameter<Value>,
    ParameterKeyPath: KeyPath<Intent, Parameter>
{
    let text: String

    public init(_ value: String) { text = value }

    public init(stringLiteral value: String) { text = value }

    public init(
        stringInterpolation: AppShortcutParameterPresentationTitleString<
            Intent, Value, Parameter, ParameterKeyPath
        >.StringInterpolation
    ) {
        text = stringInterpolation.text
    }

    public struct StringInterpolation: StringInterpolationProtocol {
        public typealias StringLiteralType = String

        var text = ""

        public init(literalCapacity: Int, interpolationCount: Int) {}

        public mutating func appendLiteral(_ literal: String) { text += literal }

        public mutating func appendInterpolation(_ subject: ParameterKeyPath) { text += "${}" }
    }
}

extension AppShortcut {
    public init<Intent, Value, Parameter, ParameterKeyPath>(
        intent: Intent, phrases: [AppShortcutPhrase<Intent>], shortTitle: LocalizedStringResource,
        systemImageName: _const String,
        parameterPresentation: AppShortcutParameterPresentation<Intent, Value, Parameter, ParameterKeyPath>
    )
    where
        Intent: AppIntent, Value: _IntentValue, Value: Sendable, Parameter: IntentParameter<Value>,
        ParameterKeyPath: KeyPath<Intent, Parameter>
    {
        // Filled here, as a constant parameter can't be handed on to the other initialiser.
        title = shortTitle
        imageName = systemImageName
        self.phrases = phrases.map(\.text)
        makeIntent = { intent }
    }
}

extension AppShortcutsProvider {
    public typealias OptionsCollection = AppShortcutOptionsCollection
    public typealias ParameterPresentation = AppShortcutParameterPresentation
    public typealias Summary = AppShortcutParameterPresentationSummary
    public typealias Title = AppShortcutParameterPresentationTitle
}
