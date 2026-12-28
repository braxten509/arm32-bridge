// Queries that find values from something seen, and the way an entity travels as a system value.
//
// Used by apps that answer the system's search by picture or sound, and by transferable entities.
// Uses the value protocol and Core Transferable. Nothing on this phone asks either.
//
// Main parts, in order: the value query, then the representation as a system value.

import CoreTransferable
import Foundation
import UniformTypeIdentifiers

public protocol IntentValueQuery: PersistentlyIdentifiable, _SupportsAppDependencies, Sendable {
    associatedtype Input: _IntentValue
    associatedtype ResultValue = Result.Result.ValueType where ResultValue == Result.Result
    associatedtype Result: ResultsCollection = [ResultValue]

    typealias ExecutionTargets = IntentExecutionTargets

    static var allowedExecutionTargets: IntentExecutionTargets { get }

    init()

    func values(for input: Input) async throws -> Result
}

extension IntentValueQuery {
    public static var allowedExecutionTargets: IntentExecutionTargets { .default }
}

extension IntentValueQuery where Self: EntityQuery {
    public static var allowedExecutionTargets: IntentExecutionTargets { .default }
}

extension AppEntity {
    public typealias ValueRepresentation = IntentValueRepresentation
}

public struct IntentValueRepresentation<Item, IntentValue>: TransferRepresentation
where Item: Transferable, IntentValue: _IntentValue, IntentValue: Sendable {
    /// The app's own functions, kept for a system that would ask for the value.
    private let exporting: (@Sendable (Item) async throws -> IntentValue)?
    private let importing: (@Sendable (IntentValue) async throws -> Item)?

    private init(
        out: (@Sendable (Item) async throws -> IntentValue)?, back: (@Sendable (IntentValue) async throws -> Item)?
    ) {
        exporting = out
        importing = back
    }

    /// Offers no data of its own: only the system would take the value.
    public var body: some TransferRepresentation {
        DataRepresentation<Item>(exportedContentType: .data) { _ in Data() }.exportingCondition { _ in false }
    }
}

extension IntentValueRepresentation where IntentValue: _SystemIntentValue {
    public init(exporting: @escaping @Sendable (Item) async throws -> IntentValue) {
        self.init(out: exporting, back: nil)
    }

    public init(
        exporting: @escaping @Sendable (Item) async throws -> IntentValue,
        importing: @escaping @Sendable (IntentValue) async throws -> Item
    ) {
        self.init(out: exporting, back: importing)
    }

    public init(importing: @escaping @Sendable (IntentValue) async throws -> Item) {
        self.init(out: nil, back: importing)
    }
}

extension IntentValueRepresentation where IntentValue == IntentPerson {
    public init(exporting: @escaping @Sendable (Item) async throws -> IntentValue) {
        self.init(out: exporting, back: nil)
    }

    public init(
        exporting: @escaping @Sendable (Item) async throws -> IntentValue,
        importing: @escaping @Sendable (IntentValue) async throws -> Item
    ) {
        self.init(out: exporting, back: importing)
    }

    public init(importing: @escaping @Sendable (IntentValue) async throws -> Item) {
        self.init(out: nil, back: importing)
    }
}
