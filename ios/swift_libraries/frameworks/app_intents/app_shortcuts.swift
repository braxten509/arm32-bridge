// The shortcuts an app offers to Siri and the Shortcuts app, with the phrases that would call them.
//
// Used by apps with an `AppShortcutsProvider`.
// Uses the intents beside this file. Neither Siri nor the Shortcuts app is on this phone, so nothing calls them.
//
// Main parts, in order: phrases, a shortcut, the builder, the provider, and its negative phrases and colors.

import Foundation

public enum AppShortcutPhraseToken {
    case applicationName
}

private var applicationName: String {
    let bundle = Bundle.main
    return (bundle.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String)
        ?? (bundle.object(forInfoDictionaryKey: "CFBundleName") as? String) ?? ""
}

public struct AppShortcutPhrase<Intent>: ExpressibleByStringInterpolation where Intent: AppIntent {
    let text: String

    public init(_ value: String) { text = value }

    public init(stringLiteral value: String) { text = value }

    public init(stringInterpolation: AppShortcutPhrase<Intent>.StringInterpolation) { text = stringInterpolation.text }

    public struct StringInterpolation: StringInterpolationProtocol {
        public typealias StringLiteralType = String

        var text = ""

        public init(literalCapacity: Int, interpolationCount: Int) { text.reserveCapacity(literalCapacity) }

        public mutating func appendLiteral(_ literal: String) { text += literal }

        public mutating func appendInterpolation(_ token: AppShortcutPhraseToken) { text += applicationName }

        public mutating func appendInterpolation<Value: _IntentValue & Sendable, Subject>(_ subject: Subject)
        where Subject: KeyPath<Intent, IntentParameter<Value>> {
            text += "${}"
        }
    }
}

public struct AppShortcut {
    let title: LocalizedStringResource?
    let imageName: String?
    let phrases: [String]
    let makeIntent: () -> any AppIntent

    public init<Intent: AppIntent>(
        intent: Intent, phrases: [AppShortcutPhrase<Intent>], shortTitle: LocalizedStringResource? = nil,
        systemImageName: _const String? = nil
    ) {
        title = shortTitle
        imageName = systemImageName
        self.phrases = phrases.map(\.text)
        makeIntent = { intent }
    }

    public init<Intent: AppIntent>(
        intent: Intent, phrases: [AppShortcutPhrase<Intent>], shortTitle: LocalizedStringResource,
        systemImageName: _const String
    ) {
        title = shortTitle
        imageName = systemImageName
        self.phrases = phrases.map(\.text)
        makeIntent = { intent }
    }
}

public protocol AppShortcutsContent {
    var appShortcuts: [AppShortcut] { get }
}

@_marker public protocol _AppShortcutsContentMarker {}
@_marker public protocol _AppShortcutsContentEmitterMarker {}
@_marker public protocol _LimitedAvailabilityAppShortcutsContentMarker {}

@usableFromInline @frozen
internal struct LimitedAvailabilityAppShortcuts: AppShortcutsContent, _AppShortcutsContentMarker,
    _AppShortcutsContentEmitterMarker, _LimitedAvailabilityAppShortcutsContentMarker
{
    @usableFromInline internal var appShortcuts: [AppShortcut]

    @usableFromInline internal init(_ appShortcuts: [AppShortcut]) { self.appShortcuts = appShortcuts }
}

@resultBuilder
public enum AppShortcutsBuilder {
    @_disfavoredOverload
    public static func buildExpression(_ component: AppShortcut) -> AppShortcut { component }

    @_disfavoredOverload
    public static func buildBlock(_ components: AppShortcut...) -> [AppShortcut] { components }
}

extension AppShortcutsBuilder {
    public static func buildExpression(_ component: AppShortcut) -> [AppShortcut] { [component] }

    public static func buildBlock(_ components: [AppShortcut]...) -> [AppShortcut] { components.flatMap { $0 } }

    public static func buildBlock() -> [AppShortcut] { [] }

    public static func buildOptional(_ appShortcuts: [AppShortcut]?) -> [AppShortcut] { appShortcuts ?? [] }

    public static func buildOptional<A: _AppShortcutsContentMarker>(_ appShortcuts: A?) -> [AppShortcut] {
        (appShortcuts as? any AppShortcutsContent)?.appShortcuts ?? []
    }

    @_disfavoredOverload
    public static func buildOptional(
        _ component: (any _AppShortcutsContentMarker & _LimitedAvailabilityAppShortcutsContentMarker)?
    ) -> [AppShortcut] {
        []
    }

    public static func buildLimitedAvailability(
        _ components: [AppShortcut]
    ) -> any _AppShortcutsContentMarker & _LimitedAvailabilityAppShortcutsContentMarker {
        LimitedAvailabilityAppShortcuts(components)
    }
}

public struct NegativeAppShortcutPhrase: ExpressibleByStringInterpolation {
    let text: String

    public init(_ phraseKey: String) { text = phraseKey }

    public init(stringLiteral value: String) { text = value }

    public init(stringInterpolation: NegativeAppShortcutPhrase.StringInterpolation) { text = stringInterpolation.text }

    public struct StringInterpolation: StringInterpolationProtocol {
        public typealias StringLiteralType = String

        var text = ""

        public init(literalCapacity: Int, interpolationCount: Int) { text.reserveCapacity(literalCapacity) }

        public mutating func appendLiteral(_ literal: String) { text += literal }

        public mutating func appendInterpolation(_ token: AppShortcutPhraseToken) { text += applicationName }
    }
}

public struct NegativeAppShortcutPhrases {
    let phrases: [NegativeAppShortcutPhrase]

    public init(phrases: [NegativeAppShortcutPhrase]) { self.phrases = phrases }
}

public enum ShortcutTileColor: Sendable {
    case red
    case orange
    case tangerine
    case yellow
    case lime
    case teal
    case lightBlue
    case blue
    case navy
    case grape
    case purple
    case pink
    case grayBlue
    case grayGreen
    case grayBrown
}

public protocol AppShortcutsProvider: Sendable {
    @AppShortcutsBuilder static var appShortcuts: [AppShortcut] { get }
    static var shortcutTileColor: ShortcutTileColor { get }
}

extension AppShortcutsProvider {
    public static var shortcutTileColor: ShortcutTileColor { .grayBlue }

    public static var negativePhrases: NegativeAppShortcutPhrases { NegativeAppShortcutPhrases(phrases: []) }

    public static func updateAppShortcutParameters() {}
}
