// Values a session keeps for its dynamic instructions and tools: properties and state.
//
// Used by dynamic instructions, profiles and tools.
// Uses the session's transcript.
//
// Main parts, in order: the keys and values, the property wrappers, then the history property.

import Foundation
import Observation

public protocol SessionPropertyKey: SendableMetatype {
    associatedtype Value
    static var defaultValue: Self.Value { get }
}

final public class SessionPropertyValues: Sendable {
    /// The values of the session whose instructions or tools are running.
    @TaskLocal static var current: SessionPropertyValues?

    private let storage = ValueStorage()
    var session: LanguageModelSession? {
        get { storage.session }
        set { storage.session = newValue }
    }

    init() {}

    final public subscript<K>(key: K.Type) -> K.Value where K: SessionPropertyKey {
        get {
            storage.value(for: ObjectIdentifier(key)) as? K.Value ?? K.defaultValue
        }
        set {
            storage.set(newValue, for: ObjectIdentifier(key))
        }
    }
}

private final class ValueStorage: @unchecked Sendable {
    private let lock = NSLock()
    private var values: [ObjectIdentifier: Any] = [:]
    weak var session: LanguageModelSession?

    func value(for key: ObjectIdentifier) -> Any? {
        lock.withLock { values[key] }
    }

    func set(_ value: Any, for key: ObjectIdentifier) {
        lock.withLock { values[key] = value }
    }
}

extension SessionPropertyValues: nonisolated Observable {}

extension SessionPropertyValues {
    final public var history: Transcript.HistoryView {
        get { session?.transcript.history ?? Transcript.HistoryView() }
        set { session?.transcript.history = newValue }
    }
}

extension LanguageModelSession {
    @propertyWrapper
    public struct SessionProperty<Value> {
        private let keyPath: ReferenceWritableKeyPath<SessionPropertyValues, Value>
        private let fallback = SessionPropertyValues()

        public init(_ keyPath: ReferenceWritableKeyPath<SessionPropertyValues, Value>) {
            self.keyPath = keyPath
        }

        public var wrappedValue: Value {
            get { (SessionPropertyValues.current ?? fallback)[keyPath: keyPath] }
            nonmutating set { (SessionPropertyValues.current ?? fallback)[keyPath: keyPath] = newValue }
        }
    }

    @propertyWrapper
    public struct SessionState<Value> {
        private let box: ValueBox<Value>

        @_silgen_name("$s16FoundationModels20LanguageModelSessionC0E5StateV12initialValueAEy_xGxyXA_tcfC")
        public init(wrappedValue value: @autoclosure @escaping () -> Value) {
            box = ValueBox(value())
        }

        public var wrappedValue: Value {
            get { box.value }
            nonmutating set { box.value = newValue }
        }

        public var projectedValue: LanguageModelSession.SessionBinding<Value> {
            LanguageModelSession.SessionBinding(box: box)
        }
    }

    @propertyWrapper
    public struct SessionBinding<Value> {
        let box: ValueBox<Value>

        public var wrappedValue: Value {
            get { box.value }
            nonmutating set { box.value = newValue }
        }

        public var projectedValue: LanguageModelSession.SessionBinding<Value> {
            self
        }
    }
}

final class ValueBox<Value> {
    var value: Value

    init(_ value: Value) {
        self.value = value
    }
}

extension LanguageModelSession.SessionProperty: @unchecked Sendable where Value: Sendable {}
extension LanguageModelSession.SessionState: @unchecked Sendable where Value: Sendable {}

extension Tool {
    public typealias SessionProperty = LanguageModelSession.SessionProperty
    public typealias SessionState = LanguageModelSession.SessionState
    public typealias SessionBinding = LanguageModelSession.SessionBinding
}

extension NSLock {
    /// Runs the body with the lock held. Apple's Foundation copies this into programs; ours has no such call.
    func withLock<Result>(_ body: () throws -> Result) rethrows -> Result {
        lock()
        defer { unlock() }
        return try body()
    }
}
