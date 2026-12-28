// The property wrapper that makes a field of an intent one of its parameters.
//
// Used by every intent with `@Parameter`, and by the parameter summaries and widget configurations.
// Uses the value protocol, and the errors for what only Siri could ask a person.
//
// Main parts, in order: what a parameter was declared with, the wrapper and its value, its context, and asking.

import Foundation

/// What a parameter was declared with, beyond its value.
struct ParameterSetup {
    var title: LocalizedStringResource?
    var description: LocalizedStringResource?
    var requestValueDialog: IntentDialog?
    var requestDisambiguationDialog: IntentDialog?
    var inputConnectionBehavior = InputConnectionBehavior.default
    /// Choices that only some kinds of value have, under their names.
    var choices: [String: Any] = [:]
    var optionsProvider: Any?
}

public enum InputConnectionBehavior {
    case `default`
    case never
    case connectToPreviousIntentResult
}

@propertyWrapper
final public class IntentParameter<Value>: @unchecked Sendable where Value: _IntentValue, Value: Sendable {
    final public let defaultValue: Value.UnwrappedType?
    final public let title: LocalizedStringResource
    let setup: ParameterSetup
    private var stored: Value?

    init(setup: ParameterSetup, defaultValue: Value.UnwrappedType?) {
        self.setup = setup
        self.defaultValue = defaultValue
        title = setup.title ?? ""
    }

    // Designated, as Apple's is: apps call the inner form of a designated initialiser too.
    public init() {
        setup = ParameterSetup()
        defaultValue = nil
        title = ""
    }

    final public var isOptional: Bool { Value.self is any ExpressibleByNilLiteral.Type }

    final public var projectedValue: IntentParameter<Value> { self }

    final public var wrappedValue: Value {
        get {
            if let value = current { return value }
            // The runner makes sure of every required value first, so only other code gets here.
            fatalError("Parameter \(String(localized: title)) has no value")
        }
        set { stored = newValue }
    }

    /// The value set, else the declared default, else none for an optional one.
    var current: Value? {
        if let stored { return stored }
        if let defaultValue, let value = defaultValue as? Value { return value }
        if let type = Value.self as? any ExpressibleByNilLiteral.Type {
            return type.init(nilLiteral: ()) as? Value
        }
        return nil
    }

    var isSet: Bool { stored != nil }
}

extension IntentParameter: AnyIntentValue {}

extension IntentParameter {
    public enum ValueState {
        case unset
        case set(Value)
    }

    final public var valueState: IntentParameter<Value>.ValueState {
        if let value = current, isSet || defaultValue != nil { return .set(value) }
        return .unset
    }
}

extension IntentParameter.ValueState: Equatable where Value: Equatable {
    public static func == (
        lhs: IntentParameter<Value>.ValueState, rhs: IntentParameter<Value>.ValueState
    ) -> Bool {
        switch (lhs, rhs) {
        case (.unset, .unset): true
        case (.set(let left), .set(let right)): left == right
        default: false
        }
    }
}

extension IntentParameter {
    final public func requestValue(_ dialog: IntentDialog? = nil) async throws -> Value.ValueType {
        throw needsValueError(dialog)
    }

    final public func requestDisambiguation(
        among itemsToDisambiguate: [Value.ValueType], dialog: IntentDialog? = nil
    ) async throws -> Value.ValueType {
        throw needsDisambiguationError(among: itemsToDisambiguate, dialog: dialog)
    }

    final public func requestConfirmation(
        for itemToConfirm: Value.ValueType, dialog: IntentDialog? = nil
    ) async throws -> Bool {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }

    final public func needsValueError(_ dialog: IntentDialog? = nil) -> AppIntentError {
        AppIntentError(kind: "needsValue", text: dialog?.full)
    }

    final public func needsDisambiguationError(
        among itemsToDisambiguate: [Value.ValueType], dialog: IntentDialog? = nil
    ) -> AppIntentError {
        AppIntentError(kind: "needsDisambiguation", text: dialog?.full)
    }

    final public func requestValue(_ dialog: IntentDialog? = nil) -> any Error {
        needsValueError(dialog)
    }
}

/// A parameter the runner makes sure of before an intent's work, which may read it.
protocol RequiredParameter {
    func resolveValue() async throws
}

extension IntentParameter: RequiredParameter {
    /// A required value that nothing set is asked of the options provider; nobody can be asked here.
    func resolveValue() async throws {
        if current != nil { return }
        if let provider = setup.optionsProvider as? any DynamicOptionsProvider,
            let offered = await offeredValue(by: provider)
        {
            stored = offered
            return
        }
        throw needsValueError(setup.requestValueDialog)
    }

    private func offeredValue(by provider: some DynamicOptionsProvider) async -> Value? {
        guard let offered = await provider.defaultResult() else { return nil }
        return offered as? Value
    }
}

public protocol AnyIntentValue: Sendable {
    associatedtype Value: _IntentValue, Sendable

    var isOptional: Bool { get }
    var title: LocalizedStringResource { get }
}

public struct IntentParameterContext<Value>: AnyIntentValue, @unchecked Sendable
where Value: _IntentValue, Value: Sendable {
    let parameter: IntentParameter<Value>

    /// The case of the same name in a unit list declared for another form of this value.
    func sameCase<Other, Choice: CaseIterable>(_ other: Other?) -> Choice? {
        other.flatMap { found in Choice.allCases.first { "\($0)" == "\(found)" } }
    }

    public var isOptional: Bool { parameter.isOptional }

    public var title: LocalizedStringResource { parameter.title }

    public func requestValue(_ dialog: IntentDialog? = nil) async throws -> Value.ValueType {
        throw parameter.needsValueError(dialog)
    }

    public func requestDisambiguation(
        among itemsToDisambiguate: [Value.ValueType], dialog: IntentDialog? = nil
    ) async throws -> Value.ValueType {
        throw parameter.needsDisambiguationError(among: itemsToDisambiguate, dialog: dialog)
    }

    public func requestConfirmation(
        for itemToConfirm: Value.ValueType, dialog: IntentDialog? = nil
    ) async throws -> Bool {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }

    public func needsValueError(_ dialog: IntentDialog? = nil) -> AppIntentError {
        parameter.needsValueError(dialog)
    }

    public func needsDisambiguationError(
        among itemsToDisambiguate: [Value.ValueType], dialog: IntentDialog? = nil
    ) -> AppIntentError {
        parameter.needsDisambiguationError(among: itemsToDisambiguate, dialog: dialog)
    }
}
