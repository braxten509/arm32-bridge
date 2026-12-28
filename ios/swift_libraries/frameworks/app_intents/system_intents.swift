// The special kinds of intents the system knows: playing, opening, live activities, widgets, focus and the rest.
//
// Used by apps whose intents run from buttons, widgets, controls and the lock screen.
// Uses `app_intent.swift` and the parameters.
//
// Main parts, in order: the marker kinds, opening, values set by controls, configurations, focus filters, deprecation,
// and errors.

import Foundation

public protocol SystemIntent: AppIntent {}
public protocol AudioPlaybackIntent: SystemIntent {}
public protocol AudioStartingIntent: SystemIntent {}
public protocol AudioRecordingIntent: SystemIntent {}
public protocol LiveActivityIntent: SystemIntent {}
public protocol LiveActivityStartingIntent: SystemIntent {}
public protocol ForegroundContinuableIntent: AppIntent {}
public protocol ProgressReportingIntent: AppIntent {}

extension ForegroundContinuableIntent {
    /// Thrown from `perform`, it ends the intent; the app is on the screen, so the runner then does what follows.
    public func needsToContinueInForegroundError(
        _ dialog: IntentDialog? = nil, continuation: (@MainActor () async throws -> Void)? = nil
    ) -> AppIntentError {
        AppIntentError(kind: "continueInForeground", text: dialog?.full, continuation: continuation)
    }

    /// The app is on the screen already, so the work is done at once.
    @discardableResult
    public func requestToContinueInForeground<ResultValue>(
        _ dialog: IntentDialog? = nil, continuation: @MainActor () async throws -> ResultValue = { () }
    ) async throws -> ResultValue where ResultValue: Sendable {
        try await continuation()
    }
}

public protocol CameraCaptureIntent: SystemIntent {
    associatedtype AppContext: Decodable, Encodable, Sendable = Never
}

extension ProgressReportingIntent {
    public var progress: Progress { Progress(totalUnitCount: -1) }
}

public protocol SetValueIntent<ValueType>: AppIntent {
    associatedtype ValueType: _IntentValue

    var value: ValueType { get set }
}

public protocol OpenIntent: SystemIntent {
    associatedtype Value: AppValue

    var target: Value { get set }
}

extension OpenIntent {
    public static var openAppWhenRun: Bool { true }

    public func perform() async throws -> some IntentResult { IntentResultContainer<Never, Never, Never, Never>() }
}

public protocol TargetContentProvidingIntent: AppIntent {
    var contentIdentifier: String { get }
}

extension TargetContentProvidingIntent {
    public var contentIdentifier: String { Self.persistentIdentifier }

    public func perform() async throws -> some IntentResult { IntentResultContainer<Never, Never, Never, Never>() }
}

extension TargetContentProvidingIntent where Self: OpenIntent {
    public var contentIdentifier: String { contentName(of: target) }

    public func perform() async throws -> some IntentResult { IntentResultContainer<Never, Never, Never, Never>() }
}

/// The id of an entity, or the value written out.
private func contentName(of value: Any) -> String {
    if let entity = value as? any AppEntity { return entityIdText(entity) }
    return "\(value)"
}

private func entityIdText(_ entity: some AppEntity) -> String { entity.id.entityIdentifierString }

public protocol ControlConfigurationIntent: AppIntent {
    associatedtype NeverResult where NeverResult == Never
}

extension ControlConfigurationIntent {
    public func perform() async throws -> NeverResult {
        fatalError("A configuration intent is never performed")
    }
}

public protocol WidgetConfigurationIntent: AppIntent {
    associatedtype NeverResult where NeverResult == Never
}

extension WidgetConfigurationIntent {
    public func perform() async throws -> NeverResult {
        fatalError("A configuration intent is never performed")
    }
}

public protocol CustomIntentMigratedAppIntent: AppIntent {
    static var intentClassName: String { get }
}

extension CustomIntentMigratedAppIntent {
    public static var persistentIdentifier: String { intentClassName }
}

public struct IntentDeprecation<ReplacementIntent> where ReplacementIntent: AppIntent {
    public var message: LocalizedStringResource
    public var replacedBy: ReplacementIntent.Type?

    public init(message: LocalizedStringResource, replacedBy: ReplacementIntent.Type?) {
        self.message = message
        self.replacedBy = replacedBy
    }

    public init(message: LocalizedStringResource) where ReplacementIntent == Never {
        self.init(message: message, replacedBy: nil)
    }

    public init(replacedBy: ReplacementIntent.Type) {
        self.init(message: "", replacedBy: replacedBy)
    }
}

public protocol DeprecatedAppIntent: AppIntent {
    associatedtype ReplacementIntent: AppIntent = Never

    static var deprecation: IntentDeprecation<ReplacementIntent> { get }
}

extension DeprecatedAppIntent {
    public static var deprecation: IntentDeprecation<Never> { IntentDeprecation(message: "") }
}

public struct FocusFilterAppContext: @unchecked Sendable {
    public let notificationFilterPredicate: NSPredicate?
    public let targetContentIdentifierPrefix: String?

    public init(notificationFilterPredicate: NSPredicate? = nil) {
        self.init(notificationFilterPredicate: notificationFilterPredicate, targetContentIdentifierPrefix: nil)
    }

    public init(notificationFilterPredicate: NSPredicate? = nil, targetContentIdentifierPrefix: String? = nil) {
        self.notificationFilterPredicate = notificationFilterPredicate
        self.targetContentIdentifierPrefix = targetContentIdentifierPrefix
    }
}

public struct FocusFilterSuggestionContext: Sendable {}

public protocol SetFocusFilterIntent: AppIntent, InstanceDisplayRepresentable {
    var appContext: FocusFilterAppContext { get }

    static func suggestedFocusFilters(for context: FocusFilterSuggestionContext) async -> [Self]
}

public enum SetFocusFilterIntentError: LocalizedError, Equatable {
    case notFound
    case missingParameterValue
}

extension SetFocusFilterIntent {
    public var appContext: FocusFilterAppContext { FocusFilterAppContext() }

    public static func suggestedFocusFilters(for context: FocusFilterSuggestionContext) async -> [Self] { [] }

    public static func invalidateFocusFilterAppContext() {}

    // No Focus is ever set on this phone, so there is never a current filter.
    public static var current: Self {
        get async throws { throw SetFocusFilterIntentError.notFound }
    }
}

public struct AppIntentError: Error, @unchecked Sendable {
    let kind: String
    let text: LocalizedStringResource?
    /// Work the intent wants done with the app in front, after it has stopped.
    var continuation: (@MainActor () async throws -> Void)?

    init(
        kind: String, text: LocalizedStringResource? = nil, continuation: (@MainActor () async throws -> Void)? = nil
    ) {
        self.kind = kind
        self.text = text
        self.continuation = continuation
    }

    public static var restartPerform: AppIntentError { AppIntentError(kind: "restartPerform") }
}

public protocol CustomAppIntentErrorConvertible {
    var appIntentError: AppIntentError { get }
}

extension AppIntentError: CustomStringConvertible {
    public var description: String { text.map { String(localized: $0) } ?? kind }
}

extension AppIntentError: CustomLocalizedStringResourceConvertible {
    public var localizedStringResource: LocalizedStringResource {
        text ?? LocalizedStringResource(stringLiteral: kind)
    }
}

extension AppIntentError: Equatable {
    public static func == (lhs: AppIntentError, rhs: AppIntentError) -> Bool {
        lhs.kind == rhs.kind && lhs.text == rhs.text
    }
}

extension AppIntentError {
    public init(wrapping error: some (Error & CustomLocalizedStringResourceConvertible)) {
        self.init(kind: "wrapped", text: error.localizedStringResource)
    }

    public init(wrapping convertible: some CustomAppIntentErrorConvertible) {
        self = convertible.appIntentError
    }

    public init(description: LocalizedStringResource) {
        self.init(kind: "described", text: description)
    }

    public init(predefinedError: AppIntentError, description: LocalizedStringResource) {
        self.init(kind: predefinedError.kind, text: description)
    }

    public enum UserActionRequired {
        public static let signin = AppIntentError(kind: "signin")
        public static let accountSetup = AppIntentError(kind: "accountSetup")
        public static let confirmation = AppIntentError(kind: "confirmation")
    }

    public enum PermissionRequired {
        public static let siri = AppIntentError(kind: "siri")
        public static let localNetwork = AppIntentError(kind: "localNetwork")
        public static let bluetooth = AppIntentError(kind: "bluetooth")
        public static let photos = AppIntentError(kind: "photos")
        public static let contacts = AppIntentError(kind: "contacts")

        public static func location(precise: Bool = false) -> AppIntentError {
            AppIntentError(kind: precise ? "preciseLocation" : "location")
        }
    }

    public enum Unrecoverable {
        public static let networkFailure = AppIntentError(kind: "networkFailure")
        public static let partialFailure = AppIntentError(kind: "partialFailure")
        public static let notAllowed = AppIntentError(kind: "notAllowed")
        public static let unknown = AppIntentError(kind: "unknown")
        public static let unsupportedOnDevice = AppIntentError(kind: "unsupportedOnDevice")
        public static let featureCurrentlyRestricted = AppIntentError(kind: "featureCurrentlyRestricted")
        public static let entityNotFound = AppIntentError(kind: "entityNotFound")
    }
}
