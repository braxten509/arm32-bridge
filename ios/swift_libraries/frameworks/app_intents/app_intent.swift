// What an intent is: its name and settings, the thing it does, and the questions only Siri could put to a person.
//
// Used by apps that declare intents, and by their buttons, widgets and shortcuts.
// Uses the results, parameters and summaries beside this file.
//
// Main parts, in order: the protocol and its usual answers, its settings' values, asking and confirming, and the
// intent that `Never` stands for.

import Foundation

public protocol _SupportsAppDependencies {}

public protocol AppIntent: PersistentlyIdentifiable, _SupportsAppDependencies, Sendable {
    associatedtype PerformResult: IntentResult
    associatedtype SummaryContent: ParameterSummary

    static var title: LocalizedStringResource { get }
    static var openAppWhenRun: Bool { get }
    static var supportedModes: IntentModes { get }
    static var authenticationPolicy: IntentAuthenticationPolicy { get }
    static var isDiscoverable: Bool { get }
    static var allowedExecutionTargets: IntentExecutionTargets { get }
    static var parameterSummary: SummaryContent { get }
    static var description: IntentDescription? { get }

    func perform() async throws -> PerformResult

    init()
}

extension AppIntent {
    public typealias ExecutionTargets = IntentExecutionTargets
    public typealias Parameter = IntentParameter
    public typealias When = ParameterSummaryWhenCondition
    public typealias Case = ParameterSummaryCaseCondition
    public typealias DefaultCase = ParameterSummaryDefaultCaseCondition
    public typealias Summary = IntentParameterSummary<Self>
    public typealias Option = IntentChoiceOption

    public static var openAppWhenRun: Bool { false }
    public static var authenticationPolicy: IntentAuthenticationPolicy { .alwaysAllowed }
    public static var description: IntentDescription? { nil }
    public static var persistentIdentifier: String { String(describing: Self.self) }
    public static var parameterSummary: some ParameterSummary { IntentParameterSummary<Self>() }
    public static var isDiscoverable: Bool { true }
    public static var allowedExecutionTargets: IntentExecutionTargets { .default }
    public static var supportedModes: IntentModes { openAppWhenRun ? .foreground : .background }
}

public enum IntentAuthenticationPolicy: Sendable {
    case alwaysAllowed
    case requiresAuthentication
    case requiresLocalDeviceAuthentication
}

public struct IntentModes: OptionSet, Hashable, Equatable, Sendable {
    public let rawValue: Int

    public init(rawValue: Int) { self.rawValue = rawValue }

    public struct ForegroundMode: Hashable, Equatable, Sendable {
        let kind: Int

        public static var immediate: ForegroundMode { ForegroundMode(kind: 0) }
        public static var deferred: ForegroundMode { ForegroundMode(kind: 1) }
        public static var dynamic: ForegroundMode { ForegroundMode(kind: 2) }
    }

    public static var background: IntentModes { IntentModes(rawValue: 1) }
    public static var foreground: IntentModes { IntentModes(rawValue: 2) }

    public static func foreground(_ foregroundMode: ForegroundMode) -> IntentModes {
        IntentModes(rawValue: 2 << foregroundMode.kind)
    }

    /// Whether the intent runs behind or in front right now.
    public struct Current: Hashable, Equatable, Sendable, CustomDebugStringConvertible {
        let isForeground: Bool

        public static var background: Current { Current(isForeground: false) }
        public static var foreground: Current { Current(isForeground: true) }

        public var canContinueInForeground: Bool { false }

        public var debugDescription: String { isForeground ? "foreground" : "background" }

        public static func == (a: Current, b: Current) -> Bool { a.isForeground == b.isForeground }

        public func hash(into hasher: inout Hasher) { hasher.combine(isForeground) }
    }
}

public struct IntentExecutionTargets: OptionSet, Sendable, Hashable, Equatable {
    public var rawValue: Int

    public init(rawValue: Int) { self.rawValue = rawValue }

    public static var `default`: IntentExecutionTargets { [.main, .appIntentsExtension, .widgetKitExtension] }
    public static var main: IntentExecutionTargets { IntentExecutionTargets(rawValue: 1) }
    public static var appIntentsExtension: IntentExecutionTargets { IntentExecutionTargets(rawValue: 2) }
    public static var widgetKitExtension: IntentExecutionTargets { IntentExecutionTargets(rawValue: 4) }

    public init(arrayLiteral elements: IntentExecutionTargets...) {
        rawValue = elements.reduce(0) { $0 | $1.rawValue }
    }

    public static func == (lhs: IntentExecutionTargets, rhs: IntentExecutionTargets) -> Bool {
        lhs.rawValue == rhs.rawValue
    }

    public func hash(into hasher: inout Hasher) { hasher.combine(rawValue) }

    public mutating func formUnion(_ other: IntentExecutionTargets) { rawValue |= other.rawValue }

    public mutating func formIntersection(_ other: IntentExecutionTargets) { rawValue &= other.rawValue }

    public mutating func formSymmetricDifference(_ other: IntentExecutionTargets) { rawValue ^= other.rawValue }
}

public struct IntentVisibility: Sendable, Hashable, Equatable {
    let kind: Int

    public static var `default`: IntentVisibility { IntentVisibility(kind: 0) }
    public static var `internal`: IntentVisibility { IntentVisibility(kind: 1) }
}

public struct IntentSystemContext: Sendable {}

extension IntentSystemContext {
    /// An intent here runs inside the app that is on the screen.
    public var currentMode: IntentModes.Current { .foreground }

    public var isVoiceOnly: Bool { false }

    public var locale: Locale { .current }

    /// Set by Siri for the moment the words were spoken; a button gives none.
    public var preciseTimestamp: Date? { nil }
}

extension AppIntent {
    public var systemContext: IntentSystemContext { IntentSystemContext() }
}

public struct IntentChoiceOption: Equatable, @unchecked Sendable {
    public let title: LocalizedStringResource
    public let style: IntentChoiceOption.Style

    public struct Style: Equatable, Hashable, Sendable {
        let kind: Int

        public static var cancel: Style { Style(kind: 1) }
        public static var destructive: Style { Style(kind: 2) }
        public static var `default`: Style { Style(kind: 0) }
    }

    public init(title: LocalizedStringResource, style: IntentChoiceOption.Style = .default) {
        self.title = title
        self.style = style
    }

    public static var cancel: IntentChoiceOption { IntentChoiceOption(title: "Cancel", style: .cancel) }

    public static func == (a: IntentChoiceOption, b: IntentChoiceOption) -> Bool {
        a.title == b.title && a.style == b.style
    }
}

public struct ConfirmationActionName: Sendable {
    let name: String

    public static let `continue` = ConfirmationActionName(name: "continue")
    public static let add = ConfirmationActionName(name: "add")
    public static let book = ConfirmationActionName(name: "book")
    public static let buy = ConfirmationActionName(name: "buy")
    public static let call = ConfirmationActionName(name: "call")
    public static let create = ConfirmationActionName(name: "create")
    public static let go = ConfirmationActionName(name: "go")
    public static let log = ConfirmationActionName(name: "log")
    public static let open = ConfirmationActionName(name: "open")
    public static let order = ConfirmationActionName(name: "order")
    public static let pay = ConfirmationActionName(name: "pay")
    public static let play = ConfirmationActionName(name: "play")
    public static let post = ConfirmationActionName(name: "post")
    public static let run = ConfirmationActionName(name: "run")
    public static let search = ConfirmationActionName(name: "search")
    public static let send = ConfirmationActionName(name: "send")
    public static let set = ConfirmationActionName(name: "set")
    public static let start = ConfirmationActionName(name: "start")
    public static let addData = ConfirmationActionName(name: "addData")
    public static let checkIn = ConfirmationActionName(name: "checkIn")
    public static let `do` = ConfirmationActionName(name: "do")
    public static let download = ConfirmationActionName(name: "download")
    public static let filter = ConfirmationActionName(name: "filter")
    public static let find = ConfirmationActionName(name: "find")
    public static let get = ConfirmationActionName(name: "get")
    public static let playSound = ConfirmationActionName(name: "playSound")
    public static let request = ConfirmationActionName(name: "request")
    public static let share = ConfirmationActionName(name: "share")
    public static let startNavigation = ConfirmationActionName(name: "startNavigation")
    public static let toggle = ConfirmationActionName(name: "toggle")
    public static let turnOff = ConfirmationActionName(name: "turnOff")
    public static let turnOn = ConfirmationActionName(name: "turnOn")
    public static let view = ConfirmationActionName(name: "view")

    public static func custom(
        acceptLabel: LocalizedStringResource, acceptAlternatives: [LocalizedStringResource],
        denyLabel: LocalizedStringResource, denyAlternatives: [LocalizedStringResource], destructive: Bool = false
    ) -> ConfirmationActionName {
        // The words are for Siri's question, which is never put here.
        ConfirmationActionName(name: "custom")
    }
}

public struct ConfirmationConditions: OptionSet, Sendable {
    public let rawValue: Int

    public init(rawValue: Int) { self.rawValue = rawValue }

    public static let lowConfidenceSource = ConfirmationConditions(rawValue: 1)
}

extension AppIntent {
    // Questions are put by Siri and the Shortcuts app, which this phone doesn't have: they end with an error.
    public func requestChoice(
        between options: [IntentChoiceOption], dialog: IntentDialog? = nil
    ) async throws -> IntentChoiceOption {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }

    public func requestConfirmation<Result: IntentResult>(
        result: Result, confirmationActionName: ConfirmationActionName = .`continue`, showPrompt: Bool = true
    ) async throws {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }

    public func requestConfirmation<Result: IntentResult>(
        output: Result, confirmationActionName: ConfirmationActionName = .`continue`, showPrompt: Bool = true
    ) async throws {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }

    public func requestConfirmation() async throws {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }

    public func requestConfirmation(
        conditions: ConfirmationConditions = [], actionName: ConfirmationActionName = .`continue`, dialog: IntentDialog
    ) async throws {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }

    public func needsToContinueInForegroundError(
        _ dialog: IntentDialog? = nil, alwaysConfirm: Bool = true
    ) -> AppIntentError {
        AppIntentError.Unrecoverable.notAllowed
    }

    public func continueInForeground(_ dialog: IntentDialog? = nil, alwaysConfirm: Bool = true) async throws {
        throw AppIntentError.Unrecoverable.notAllowed
    }
}

extension Never: AppIntent {
    public typealias PerformResult = IntentResultContainer<Never, Never, Never, Never>

    public static var title: LocalizedStringResource = ""

    public init() { fatalError("Never has no values") }

    public func perform() async throws -> IntentResultContainer<Never, Never, Never, Never> {
        switch self {}
    }
}
