// Stores an app brings: their objects are worked with in memory, fetched from them and saved to them.
//
// Used by the context and what its container shares.
// Uses the data store protocols and Core Data's working store.
//
// Main parts, in order: what a store has taken early, the container's side, a store with its entities,
// fetching, filling the working store and saving.

import Foundation
import CoreData

protocol StoreBinding: AnyObject {
    var name: String { get }
    var identifier: String { get }
    var entities: Set<String> { get }
    func erase() throws
    func fetch<T: PersistentModel>(_ descriptor: FetchDescriptor<T>, in context: ModelContext) throws -> [T]
    func count<T: PersistentModel>(_ descriptor: FetchDescriptor<T>, in context: ModelContext) throws -> Int
    func save(
        inserted: [any PersistentModel], updated: [any PersistentModel], deleted: [any PersistentModel],
        in context: ModelContext
    ) throws
}

/// What an app's own store has saved while Core Data has not: a save tried again must not send it again.
struct CommittedChanges {
    var inserted: Set<ObjectIdentifier> = []
    var deleted: Set<ObjectIdentifier> = []
    /// Models deleted after such a store took them as new, which it has to be told of.
    var orphaned: [any PersistentModel] = []
}

extension ContainerCore {
    private func binding(for type: any PersistentModel.Type) -> (any StoreBinding)? {
        if custom.isEmpty { return nil }
        let name = ModelShape.of(type).name
        return custom.first { $0.entities.contains(name) }
    }

    func fetchFromCustomStore<T: PersistentModel>(_ descriptor: FetchDescriptor<T>, in context: ModelContext) throws
        -> [T]? {
        try binding(for: T.self)?.fetch(descriptor, in: context)
    }

    func countInCustomStore<T: PersistentModel>(_ descriptor: FetchDescriptor<T>, in context: ModelContext) throws
        -> Int? {
        try binding(for: T.self)?.count(descriptor, in: context)
    }

    func saveCustomStores(
        _ context: ModelContext, inserted: Set<NSManagedObject>, updated: Set<NSManagedObject>,
        deleted: Set<NSManagedObject>
    ) throws {
        if custom.isEmpty { return }
        // Nothing is sent anywhere until Core Data's own rules pass, or a store would keep what is then refused.
        for object in inserted { try object.validateForInsert() }
        for object in updated { try object.validateForUpdate() }
        for object in deleted { try object.validateForDelete() }
        for store in custom {
            let own: (Set<NSManagedObject>) -> [any PersistentModel] = { objects in
                objects.filter { store.entities.contains($0.entity.name ?? "") }
                    .compactMap { context.records[ObjectIdentifier($0)]?.model }
            }
            let taken = context.committed
            let added = own(inserted.filter { !taken.inserted.contains(ObjectIdentifier($0)) })
            // What the store has already taken as new is by now an object it knows.
            let changed = own(updated) + own(inserted.filter { taken.inserted.contains(ObjectIdentifier($0)) })
            let orphaned = taken.orphaned.filter { store.entities.contains($0.storage.shape.name) }
            let removed = own(deleted.filter { !taken.deleted.contains(ObjectIdentifier($0)) }) + orphaned
            if added.isEmpty && changed.isEmpty && removed.isEmpty { continue }
            try store.save(inserted: added, updated: changed, deleted: removed, in: context)
            context.committed.inserted.formUnion(added.compactMap { $0.storage.object.map { ObjectIdentifier($0) } })
            context.committed.deleted.formUnion(removed.compactMap { $0.storage.object.map { ObjectIdentifier($0) } })
            context.committed.orphaned.removeAll { gone in orphaned.contains { $0 === gone } }
        }
    }
}

final class CustomStore<Store: DataStore>: StoreBinding {
    let store: Store
    let name: String
    let entities: Set<String>

    init(store: Store, name: String, entities: Set<String>) {
        self.store = store
        self.name = name
        self.entities = entities
    }

    var identifier: String { store.identifier }

    func erase() throws {
        try store.erase()
    }

    func fetch<T: PersistentModel>(_ descriptor: FetchDescriptor<T>, in context: ModelContext) throws -> [T] {
        store.initializeState(for: context.editingState)
        var here = false
        let result: DataStoreFetchResult<T, Store.Snapshot>
        do {
            result = try store.fetch(DataStoreFetchRequest(editingState: context.editingState, descriptor: descriptor))
        } catch DataStoreError.preferInMemoryFilter, DataStoreError.preferInMemorySort,
                DataStoreError.invalidPredicate {
            here = true
            let everything = DataStoreFetchRequest(
                editingState: context.editingState, descriptor: FetchDescriptor<T>())
            result = try store.fetch(everything)
        }
        let fetched = try fill(context, result.fetchedSnapshots, related: Array(result.relatedSnapshots.values))
        var models = fetched.compactMap { context.lookUp($0) as? T }
        if descriptor.includePendingChanges {
            models.removeAll { $0.isDeleted }
            for object in context.store.insertedObjects {
                guard let model = context.records[ObjectIdentifier(object)]?.model as? T,
                      !models.contains(where: { $0 === model })
                else { continue }
                if try descriptor.predicate.map({ try $0.evaluate(model) }) ?? true { models.append(model) }
            }
        }
        if !here { return models }
        if let predicate = descriptor.predicate { models = try models.filter { try predicate.evaluate($0) } }
        models.sort { first, second in
            for order in descriptor.sortBy {
                let result = order.compare(first, second)
                if result != .orderedSame { return result == .orderedAscending }
            }
            return false
        }
        models.removeFirst(min(descriptor.fetchOffset ?? 0, models.count))
        if let limit = descriptor.fetchLimit, models.count > limit { models.removeLast(models.count - limit) }
        return models
    }

    func count<T: PersistentModel>(_ descriptor: FetchDescriptor<T>, in context: ModelContext) throws -> Int {
        if !context.hasChanges {
            let request = DataStoreFetchRequest(editingState: context.editingState, descriptor: descriptor)
            if let count = try? store.fetchCount(request) { return count }
        }
        return try fetch(descriptor, in: context).count
    }

    /// Puts snapshots into the working store through a context of its own, so the asking one sees them as saved.
    ///
    /// The app's store is read at every fetch: an object that is here already takes its new values, unless the
    /// asking context has changes of its own on it.
    private func fill(_ context: ModelContext, _ fetched: [Store.Snapshot], related: [Store.Snapshot]) throws
        -> [PersistentIdentifier] {
        let container = context.owner
        let apart = NSManagedObjectContext(concurrencyType: .privateQueueConcurrencyType)
        apart.persistentStoreCoordinator = container.coordinator
        var objects: [(object: NSManagedObject, snapshot: DefaultSnapshot, shape: ModelShape, known: Bool)] = []
        for snapshot in fetched + related {
            guard let values = SnapshotApplying.standard(snapshot) else { continue }
            let identifier = values.persistentIdentifier
            guard let type = container.modelType(named: identifier.entityName),
                  let entity = container.entity(named: identifier.entityName)
            else { continue }
            if let name = container.objectName(of: identifier) {
                if let held = context.store.registeredObject(for: name),
                   held.isInserted || held.isUpdated || held.isDeleted { continue }
                // The object may be another context's that was never saved.
                if (try? apart.existingObject(with: name)) != nil {
                    objects.append((apart.object(with: name), values, ModelShape.of(type), true))
                    continue
                }
            }
            let object = NSManagedObject(entity: entity, insertInto: apart)
            try apart.obtainPermanentIDs(for: [object])
            container.connect(identifier, object.objectID)
            objects.append((object, values, ModelShape.of(type), false))
        }
        var reread: [NSManagedObjectID] = []
        var added = false
        for (object, snapshot, shape, known) in objects {
            let before = known ? held(by: object) : []
            write(snapshot, of: shape, into: object, known: known, apart: apart, container: container)
            if !known {
                added = true
            } else if !zip(before, held(by: object)).allSatisfy({ same($0.0, $0.1) }) {
                reread.append(object.objectID)
            }
        }
        if added || !reread.isEmpty { try apart.save() }
        for name in reread {
            guard let object = context.store.registeredObject(for: name) else { continue }
            context.store.refresh(object, mergeChanges: false)
            context.records[ObjectIdentifier(object)]?.model.storage.announceAll()
        }
        return fetched.map(\.persistentIdentifier)
    }

    private func write(
        _ snapshot: DefaultSnapshot, of shape: ModelShape, into object: NSManagedObject, known: Bool,
        apart: NSManagedObjectContext, container: ContainerCore
    ) {
        let storage = ModelStorage(declared: shape.type)
        for property in shape.properties where !property.isTransient {
            let raw = snapshot.values[property.name]
            // What a snapshot leaves out is empty, also where a new object starts with a default.
            if raw == nil && !property.isOptional { continue }
            if property.kind.isRelationship {
                let named = (raw as? [PersistentIdentifier]) ?? (raw as? PersistentIdentifier).map { [$0] } ?? []
                let others = named.compactMap { container.objectName(of: $0) }.map { apart.object(with: $0) }
                if case .toOne = property.kind {
                    object.setValue(others.first, forKey: property.name)
                } else {
                    object.setValue(NSSet(array: others), forKey: property.name)
                }
            } else {
                let value = raw.flatMap { ValueConversion.swiftValue($0, property.kind, property.type) }
                storage.write(value, to: property, object)
            }
        }
    }

    /// Everything an object holds, in a fixed order, its sets copied so that later changes leave them be.
    private func held(by object: NSManagedObject) -> [Any?] {
        let names = object.entity.attributesByName.keys.sorted() + object.entity.relationshipsByName.keys.sorted()
        return names.map { name in
            let value = object.value(forKey: name)
            if let set = value as? NSSet { return NSSet(array: set.allObjects) }
            return value
        }
    }

    private func same(_ first: Any?, _ second: Any?) -> Bool {
        guard let first, let second else { return first == nil && second == nil }
        return (first as AnyObject).isEqual(second)
    }

    private func snapshot(of model: any PersistentModel) -> Store.Snapshot {
        var related: [PersistentIdentifier: any BackingData] = [:]
        return Store.Snapshot(from: backing(of: model), relatedBackingDatas: &related)
    }

    private func backing<Model: PersistentModel>(of model: Model) -> any BackingData {
        model.persistentBackingData
    }

    func save(
        inserted: [any PersistentModel], updated: [any PersistentModel], deleted: [any PersistentModel],
        in context: ModelContext
    ) throws {
        store.initializeState(for: context.editingState)
        let added = inserted.map { snapshot(of: $0) }
        let request = DataStoreSaveChangesRequest(
            inserted: added, updated: updated.map { snapshot(of: $0) },
            deleted: deleted.map { snapshot(of: $0) }, editingState: context.editingState)
        let result = try store.save(request)
        let objects = inserted.compactMap { $0.storage.object }
        try context.store.obtainPermanentIDs(for: objects)
        for model in inserted {
            guard let object = model.storage.object else { continue }
            let temporary = model.persistentModelID
            let lasting = result.remappedIdentifiers[temporary]
                ?? PersistentIdentifier(
                    store: result.storeIdentifier, entity: temporary.entityName, key: temporary.id.key,
                    isTemporary: false)
            context.owner.connect(lasting, object.objectID)
            model.storage.identifier = lasting
            context.alias(model, for: lasting)
        }
    }
}
