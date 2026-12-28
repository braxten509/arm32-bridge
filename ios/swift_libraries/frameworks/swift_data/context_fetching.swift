// How a context searches: the store does what it can, the rest is filtered and sorted here.
//
// Used by model_context.swift.
// Uses predicate_translation.swift, custom_stores.swift and Core Data's fetch requests.
//
// Main parts, in order: what a search asks the store, finding, counting and identifiers.

import Foundation
import CoreData

/// A search split into the store's part and the part done here.
private struct Search<T: PersistentModel> {
    let request: NSFetchRequest<NSManagedObject>
    /// The predicate, when the store could not take it.
    let filter: Predicate<T>?
    let sort: [SortDescriptor<T>]
    let offset: Int
    let limit: Int?

    var isWhole: Bool { filter == nil && sort.isEmpty }
}

extension ModelContext {
    private func search<T: PersistentModel>(_ descriptor: FetchDescriptor<T>) throws -> Search<T> {
        let shape = ModelShape.of(T.self)
        guard let entity = owner.entity(named: shape.name), let name = entity.name else {
            throw SwiftDataError.configurationSchemaNotFoundInContainerSchema
        }
        let request = NSFetchRequest<NSManagedObject>(entityName: name)
        request.includesPendingChanges = descriptor.includePendingChanges
        var filter: Predicate<T>?
        if let predicate = descriptor.predicate {
            if let refused = PredicateTranslation.refusedType(in: predicate.expression) {
                throw SwiftDataError(
                    .unsupportedPredicate,
                    explanation: "Unsupported Predicate: Captured/constant values of type '\(refused)' "
                        + "are not supported")
            }
            if let translated = PredicateTranslation.translate(predicate, shape: shape, context: self) {
                request.predicate = translated
            } else {
                filter = predicate
            }
        }
        var sort = descriptor.sortBy
        if let translated = ModelContext.stored(sort, shape: shape) {
            request.sortDescriptors = translated
            sort = []
        }
        var offset = descriptor.fetchOffset ?? 0
        var limit = descriptor.fetchLimit
        if filter == nil && sort.isEmpty {
            request.fetchOffset = offset
            request.fetchLimit = limit ?? 0
            offset = 0
            limit = nil
            // Core Data's "no limit" is 0; a limit of none at all is taken care of here.
            if descriptor.fetchLimit == 0 { limit = 0 }
        }
        return Search(request: request, filter: filter, sort: sort, offset: offset, limit: limit)
    }

    /// The order as the store takes it, or nil when some part of it has to be compared here.
    private static func stored<T: PersistentModel>(_ sort: [SortDescriptor<T>], shape: ModelShape)
        -> [NSSortDescriptor]? {
        var result: [NSSortDescriptor] = []
        for descriptor in sort {
            guard let keyPath = descriptor.keyPath, let name = shape.name(of: keyPath),
                  let property = shape.property(named: name), property.kind.isComparable,
                  property.columns.isEmpty, !property.isTransient
            else { return nil }
            let ascending = descriptor.order == .forward
            if case .text = property.kind {
                let selector: Selector
                if descriptor.stringComparator == String.StandardComparator.localizedStandard {
                    selector = NSSelectorFromString("localizedStandardCompare:")
                } else if descriptor.stringComparator == String.StandardComparator.localized {
                    selector = NSSelectorFromString("localizedCompare:")
                } else {
                    return nil
                }
                result.append(NSSortDescriptor(key: name, ascending: ascending, selector: selector))
            } else {
                result.append(NSSortDescriptor(key: name, ascending: ascending))
            }
        }
        return result
    }

    private func run<T: PersistentModel>(_ search: Search<T>) throws -> [T] {
        var models = try store.fetch(search.request).compactMap { object -> T? in
            let model = self.model(holding: object)
            model?.storage.unrefreshed = [:]
            return model as? T
        }
        if let filter = search.filter { models = try models.filter { try filter.evaluate($0) } }
        if !search.sort.isEmpty {
            models.sort { first, second in
                for descriptor in search.sort {
                    switch descriptor.compare(first, second) {
                    case .orderedAscending: return true
                    case .orderedDescending: return false
                    case .orderedSame: continue
                    }
                }
                return false
            }
        }
        if search.offset > 0 { models.removeFirst(min(search.offset, models.count)) }
        if let limit = search.limit, models.count > limit { models.removeLast(models.count - limit) }
        return models
    }

    func found<T: PersistentModel>(_ descriptor: FetchDescriptor<T>) throws -> [T] {
        catchUp()
        if let custom = try owner.fetchFromCustomStore(descriptor, in: self) { return custom }
        return try run(search(descriptor))
    }

    func count<T: PersistentModel>(_ descriptor: FetchDescriptor<T>) throws -> Int {
        catchUp()
        if let custom = try owner.countInCustomStore(descriptor, in: self) { return custom }
        let search = try self.search(descriptor)
        if search.isWhole && search.limit == nil && search.offset == 0 {
            return try store.count(for: search.request)
        }
        return try run(search).count
    }

    func identifiers<T: PersistentModel>(_ descriptor: FetchDescriptor<T>) throws -> [PersistentIdentifier] {
        // Apple's refuses an order together with changes that are not saved yet.
        if !descriptor.sortBy.isEmpty && descriptor.includePendingChanges {
            throw SwiftDataError.sortingPendingChangesWithIdentifiers
        }
        return try found(descriptor).map(\.persistentModelID)
    }
}
