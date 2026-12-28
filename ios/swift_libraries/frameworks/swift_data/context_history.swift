// Reads and trims the store's history for a context.
//
// Used by model_context.swift and history_observer.swift.
// Uses Core Data's persistent history and the types of default_history.swift.
//
// Main parts, in order: fetching, deleting, and turning Core Data's changes into SwiftData's.

import Foundation
import CoreData

/// One transaction of one store.
private struct HistoryPlace: Hashable {
    let store: String
    let number: Int64
}

extension ModelContext {
    func history<T: HistoryTransaction>(_ descriptor: HistoryDescriptor<T>) throws -> [T] {
        if !ValueKind.isSame(T.self, DefaultHistoryTransaction.self) {
            throw SwiftDataError.invalidTransactionFetchRequest
        }
        var found = try allTransactions().compactMap { change($0) as? T }
        try DefaultHistoryToken.searching {
            if let predicate = descriptor.predicate { found = try found.filter { try predicate.evaluate($0) } }
            if descriptor.sortBy.isEmpty { return }
            found.sort { first, second in
                for order in descriptor.sortBy {
                    let result = order.compare(first, second)
                    if result != .orderedSame { return result == .orderedAscending }
                }
                return false
            }
        }
        if descriptor.fetchLimit > 0 && found.count > descriptor.fetchLimit {
            found.removeLast(found.count - Int(descriptor.fetchLimit))
        }
        return found
    }

    /// Forgets exactly the transactions the descriptor finds, through our Core Data's own request for it.
    func removeHistory<T: HistoryTransaction>(_ descriptor: HistoryDescriptor<T>) throws {
        let matching = try history(descriptor).compactMap { $0 as? DefaultHistoryTransaction }
        if matching.isEmpty { return }
        let numbers = Set(matching.map { HistoryPlace(store: $0.storeIdentifier, number: $0.transactionIdentifier) })
        let picked = try allTransactions().filter {
            numbers.contains(HistoryPlace(store: $0.storeID, number: $0.transactionNumber))
        }
        let selector = NSSelectorFromString("gamebridgeDeleteHistoryTransactions:")
        guard let request = (NSPersistentHistoryChangeRequest.self as AnyObject)
            .perform(selector, with: picked as NSArray)?.takeUnretainedValue() as? NSPersistentStoreRequest
        else { return }
        _ = try store.execute(request)
    }

    private func allTransactions() throws -> [NSPersistentHistoryTransaction] {
        let request = NSPersistentHistoryChangeRequest.fetchHistory(after: Date.distantPast)
        let result = try store.execute(request) as? NSPersistentHistoryResult
        return result?.result as? [NSPersistentHistoryTransaction] ?? []
    }

    private func change(_ transaction: NSPersistentHistoryTransaction) -> DefaultHistoryTransaction {
        let number = transaction.transactionNumber
        let changes = (transaction.changes ?? []).compactMap { change -> HistoryChange? in
            guard let name = change.changedObjectID.entity.name, let type = owner.modelType(named: name) else {
                return nil
            }
            return made(change, of: type, number: number)
        }
        return DefaultHistoryTransaction(
            timestamp: transaction.timestamp, changes: changes,
            token: DefaultHistoryToken(store: transaction.storeID, number: number), transactionIdentifier: number,
            storeIdentifier: transaction.storeID, bundleIdentifier: transaction.bundleID,
            processIdentifier: transaction.processID, author: transaction.author)
    }

    private func made<Model: PersistentModel>(
        _ change: NSPersistentHistoryChange, of type: Model.Type, number: Int64
    ) -> HistoryChange? {
        let shape = ModelShape.of(type)
        let identifier = owner.identifier(of: change.changedObjectID)
        switch change.changeType {
        case .insert:
            return .insert(DefaultHistoryInsert<Model>(
                changeIdentifier: change.changeID, transactionIdentifier: number,
                changedPersistentIdentifier: identifier))
        case .update:
            var seen: Set<String> = []
            var paths: [any PartialKeyPath<Model> & Sendable] = []
            for column in change.updatedProperties ?? [] {
                guard let property = ModelContext.property(of: shape, stored: column.name),
                      seen.insert(property.name).inserted, let path = property.keyPath as? PartialKeyPath<Model>
                else { continue }
                paths.append(unsafeBitCast(path, to: (any PartialKeyPath<Model> & Sendable).self))
            }
            return .update(DefaultHistoryUpdate<Model>(
                changeIdentifier: change.changeID, transactionIdentifier: number,
                changedPersistentIdentifier: identifier, updatedAttributes: paths))
        case .delete:
            // Only the attributes that keep their value on deletion are in it.
            let tombstone = change.tombstone ?? [:]
            var kept: [AnyKeyPath: Any] = [:]
            for property in shape.properties where !property.kind.isRelationship {
                var value = ModelStorage.value(of: property) { tombstone[$0] }
                // Apple's hands a text back as the store's object, not a Swift `String`: it prints without quotes.
                if case .text = property.kind, let text = value as? String { value = text as NSString }
                kept[property.keyPath] = value
            }
            return .delete(DefaultHistoryDelete<Model>(
                changeIdentifier: change.changeID, transactionIdentifier: number,
                changedPersistentIdentifier: identifier, tombstone: HistoryTombstone<Model>(values: kept)))
        @unknown default:
            return nil
        }
    }

    /// The property an attribute of the store belongs to.
    private static func property(of shape: ModelShape, stored name: String) -> ModelProperty? {
        shape.properties.first { $0.columns.contains { $0.attribute == name } } ?? shape.property(named: name)
    }
}
