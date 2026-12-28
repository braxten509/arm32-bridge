// What an app hands the system beside its intents: the things they depend on, donations, packages and relevance.
//
// Used by apps at start and after a person does something; the runner asks for the dependencies.
// Uses the intents and display representations beside this file.
//
// Main parts, in order: dependencies, donations, relevant intents, and packages.

import Foundation

public final class AppDependencyManager: @unchecked Sendable {
    nonisolated(unsafe) public static let shared = AppDependencyManager()

    enum Provider {
        case made(@Sendable () throws -> Any)
        case awaited(@Sendable () async throws -> Any)
    }

    private let lock = NSLock()
    private var providers: [AnyHashable: Provider] = [:]
    private var values: [AnyHashable: Any] = [:]

    public init() {}

    private func set(_ provider: Provider, for key: AnyHashable) {
        lock.lock()
        providers[key] = provider
        values[key] = nil
        lock.unlock()
    }

    @_silgen_name("$s10AppIntents0A17DependencyManagerC3add3key10dependencyys11AnyHashableVSg_xyXAts8SendableRzlF")
    @_disfavoredOverload
    final public func add<Dependency: Sendable>(
        key: AnyHashable? = nil, dependency dependencyProvider: @autoclosure @escaping @Sendable () -> Dependency
    ) {
        set(.made(dependencyProvider), for: key ?? AnyHashable(ObjectIdentifier(Dependency.self)))
    }

    @_silgen_name("$s10AppIntents0A17DependencyManagerC3add3key10dependencyys11AnyHashableVSg_xyKcyXAts8SendableRzlF")
    final public func add<Dependency: Sendable>(
        key: AnyHashable? = nil,
        dependency dependencyProvider: @autoclosure @escaping () -> @Sendable () throws -> Dependency
    ) {
        let make = dependencyProvider()
        set(.made(make), for: key ?? AnyHashable(ObjectIdentifier(Dependency.self)))
    }

    @_silgen_name("$s10AppIntents0A17DependencyManagerC3add3key10dependencyys11AnyHashableVSg_xyYaKcts8SendableRzlF")
    final public func add<Dependency: Sendable>(
        key: AnyHashable? = nil, dependency dependencyProvider: @escaping @Sendable () async throws -> Dependency
    ) {
        set(.awaited(dependencyProvider), for: key ?? AnyHashable(ObjectIdentifier(Dependency.self)))
    }

    func known(_ key: AnyHashable) -> (value: Any?, provider: Provider?) {
        lock.lock()
        defer { lock.unlock() }
        return (values[key], providers[key])
    }

    func keep(_ value: Any, for key: AnyHashable) {
        lock.lock()
        values[key] = value
        lock.unlock()
    }
}

extension AppDependencyManager {
    public enum Error<Value>: LocalizedError, @unchecked Sendable {
        case failedToRetrieveDependency(AnyHashable, Value.Type)
        case failedToLoadDependency(AnyHashable, Value.Type)
        case incorrectDependencyType(AnyHashable, Value.Type, any Any.Type)

        public var errorDescription: String? {
            switch self {
            case .failedToRetrieveDependency(let key, let type): "No dependency of type \(type) under \(key)"
            case .failedToLoadDependency(let key, let type): "The dependency of type \(type) under \(key) didn't load"
            case .incorrectDependencyType(let key, let type, let other):
                "The dependency under \(key) is \(other), not \(type)"
            }
        }
    }
}

/// A dependency the runner can fetch before an intent runs.
protocol ResolvableDependency {
    func resolve() async throws
}

@propertyWrapper
final public class AppDependency<Value>: @unchecked Sendable where Value: Sendable {
    private let key: AnyHashable
    private let manager: AppDependencyManager
    private let fallback: (() async throws -> Value)?
    private let immediate: (() -> Value)?
    private var stored: Value?

    private init(
        key: AnyHashable?, manager: AppDependencyManager, immediate: (() -> Value)?,
        fallback: (() async throws -> Value)?
    ) {
        self.key = key ?? AnyHashable(ObjectIdentifier(Value.self))
        self.manager = manager
        self.immediate = immediate
        self.fallback = fallback
    }

    public convenience init(key: AnyHashable? = nil, manager: AppDependencyManager = .shared) {
        self.init(key: key, manager: manager, immediate: nil, fallback: nil)
    }

    public convenience init(
        key: AnyHashable? = nil, manager: AppDependencyManager = .shared,
        default defaultValueProvider: @autoclosure @escaping () -> Value
    ) {
        self.init(key: key, manager: manager, immediate: defaultValueProvider, fallback: nil)
    }

    public convenience init(
        key: AnyHashable? = nil, manager: AppDependencyManager = .shared,
        default defaultValueProvider: @escaping () async throws -> Value
    ) {
        self.init(key: key, manager: manager, immediate: nil, fallback: defaultValueProvider)
    }

    final public var projectedValue: AppDependency<Value> { self }

    final public var wrappedValue: Value {
        get {
            if let stored { return stored }
            let found = manager.known(key)
            if let value = found.value as? Value { return value }
            if case .made(let make) = found.provider, let value = (try? make()) as? Value {
                manager.keep(value, for: key)
                return value
            }
            if let immediate { return immediate() }
            fatalError("No dependency of type \(Value.self) was added to AppDependencyManager")
        }
        set { stored = newValue }
    }
}

extension AppDependency: ResolvableDependency {
    func resolve() async throws {
        if stored != nil { return }
        let found = manager.known(key)
        if found.value is Value { return }
        switch found.provider {
        case .made(let make):
            if let value = try make() as? Value { manager.keep(value, for: key) }
        case .awaited(let make):
            if let value = try await make() as? Value { manager.keep(value, for: key) }
        case nil:
            if let fallback {
                stored = try await fallback()
            } else if immediate == nil {
                throw AppDependencyManager.Error<Value>.failedToRetrieveDependency(key, Value.self)
            }
        }
    }
}

public struct IntentDonationIdentifier: Hashable, Codable, Sendable {
    let number: UUID

    public init(from decoder: any Decoder) throws { number = try UUID(from: decoder) }

    init() { number = UUID() }

    public func encode(to encoder: any Encoder) throws { try number.encode(to: encoder) }
}

public struct IntentDonationMatchingPredicate: @unchecked Sendable {
    let matches: (Donation) -> Bool

    public static func donationIdentifier(_ identifier: IntentDonationIdentifier) -> IntentDonationMatchingPredicate {
        donationIdentifiers([identifier])
    }

    public static func entityIdentifier(_ identifier: EntityIdentifier) -> IntentDonationMatchingPredicate {
        entityIdentifiers([identifier])
    }

    public static func intentType(
        _ intentType: any AppIntent.Type, entityIdentifier: EntityIdentifier? = nil
    ) -> IntentDonationMatchingPredicate {
        IntentDonationMatchingPredicate { donation in donation.type == ObjectIdentifier(intentType) }
    }

    public static func donationIdentifiers(
        _ identifiers: [IntentDonationIdentifier]
    ) -> IntentDonationMatchingPredicate {
        IntentDonationMatchingPredicate { identifiers.contains($0.identifier) }
    }

    public static func entityIdentifiers(_ identifiers: [EntityIdentifier]) -> IntentDonationMatchingPredicate {
        IntentDonationMatchingPredicate { donation in donation.entities.contains(where: identifiers.contains) }
    }
}

struct Donation {
    let identifier: IntentDonationIdentifier
    let type: ObjectIdentifier
    let entities: [EntityIdentifier]
}

/// The donations of this run; Siri, which would learn from them, isn't here.
private final class Donations: @unchecked Sendable {
    static let shared = Donations()

    private let lock = NSLock()
    private var kept: [Donation] = []

    func add(_ donation: Donation) {
        lock.lock()
        kept.append(donation)
        if kept.count > 200 { kept.removeFirst() }
        lock.unlock()
    }

    func remove(_ predicate: IntentDonationMatchingPredicate) -> [IntentDonationIdentifier] {
        lock.lock()
        defer { lock.unlock() }
        let removed = kept.filter(predicate.matches).map(\.identifier)
        kept.removeAll(where: predicate.matches)
        return removed
    }
}

public struct IntentDonationManager: Sendable {
    nonisolated(unsafe) public static let shared = IntentDonationManager()

    private func record(_ intent: some AppIntent) -> IntentDonationIdentifier {
        let identifier = IntentDonationIdentifier()
        let intentType: Any.Type = type(of: intent)
        Donations.shared.add(Donation(identifier: identifier, type: ObjectIdentifier(intentType), entities: []))
        return identifier
    }

    @discardableResult
    public func donate(intent: some AppIntent) async throws -> IntentDonationIdentifier { record(intent) }

    @discardableResult
    public func donate(
        intent: some AppIntent, result: some IntentResult
    ) async throws -> IntentDonationIdentifier {
        record(intent)
    }

    @discardableResult
    public func donate(intent: some AppIntent) -> IntentDonationIdentifier { record(intent) }

    @discardableResult
    public func donate(intent: some AppIntent, result: some IntentResult) -> IntentDonationIdentifier {
        record(intent)
    }

    @discardableResult
    public func deleteDonations(
        matching predicate: IntentDonationMatchingPredicate
    ) async throws -> [IntentDonationIdentifier] {
        Donations.shared.remove(predicate)
    }
}

extension AppIntent {
    @discardableResult
    public func donate() async throws -> IntentDonationIdentifier {
        try await IntentDonationManager.shared.donate(intent: self)
    }

    @discardableResult
    public func donate() -> IntentDonationIdentifier {
        IntentDonationManager.shared.donate(intent: self)
    }

    @discardableResult
    public func donate(result: some IntentResult) async throws -> IntentDonationIdentifier {
        try await IntentDonationManager.shared.donate(intent: self, result: result)
    }

    @discardableResult
    public func donate(result: some IntentResult) -> IntentDonationIdentifier {
        IntentDonationManager.shared.donate(intent: self, result: result)
    }
}

public protocol AppIntentsPackage {
    static var includedPackages: [any AppIntentsPackage.Type] { get }
}

extension AppIntentsPackage {
    public static var includedPackages: [any AppIntentsPackage.Type] { [] }
}

public protocol AppIntentsExtension {
    init()
}
