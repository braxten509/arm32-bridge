// What changes a context's objects: inserting, writing relationships, deleting, undo and rolling back.
//
// Used by model_context.swift and model_storage.swift.
// Uses Core Data, context_saving.swift, and Foundation's undo manager and notices.
//
// Main parts, in order: insert, write, delete, batch delete, rollback, emptying and autosave.

import Foundation
import CoreData

extension Notification.Name {
    /// Posted by a context after any change, saved or not; the SwiftUI layer's queries listen.
    static let modelContextChanged = Notification.Name("gamebridge.SwiftData.contextChanged")
}

extension ModelContext {
    func insert(model: any PersistentModel) {
        catchUp()
        let storage = model.storage
        if storage.context === self {
            if storage.isDeleted, let object = storage.object {
                // Inserting a deleted model again brings it back.
                store.insert(object)
                storage.isDeleted = false
                changed()
            }
            return
        }
        if storage.context != nil { return }
        guard let entity = owner.entity(named: storage.shape.name) else {
            fatalError("\(storage.shape.name) is not part of this container's schema")
        }
        let values = storage.values
        storage.values = [:]
        storage.isDeleted = false
        let object = NSManagedObject(entity: entity, insertInto: store)
        storage.object = object
        storage.context = self
        register(object, model)
        // Plain values first, so that a model this one leads to sees them.
        for property in storage.shape.properties where !property.kind.isRelationship {
            // One that was set to nil is written too, over the default the store's model starts it with.
            if let value = values[property.name] {
                storage.write(ValueConversion.flattened(value), to: property, object)
            }
        }
        for property in storage.shape.properties where property.kind.isRelationship {
            guard let value = ValueConversion.flattened(values[property.name]) else { continue }
            relate(value, to: property, of: storage, object)
        }
        undo?.registerUndo(withTarget: self) { context in context.delete(model: model) }
        changed()
    }

    /// Writes a value of a model this context holds.
    func write(_ value: Any, to property: ModelProperty, of storage: ModelStorage) {
        guard let object = storage.object else { return }
        if let undo, !property.isTransient {
            let before = storage.read(property, from: object)
            undo.registerUndo(withTarget: self) { context in context.write(before as Any, to: property, of: storage) }
        }
        if property.kind.isRelationship {
            relate(value, to: property, of: storage, object)
        } else {
            storage.write(value, to: property, object)
        }
        changed()
    }

    private func relate(
        _ value: Any, to property: ModelProperty, of storage: ModelStorage, _ object: NSManagedObject
    ) {
        let targets = ModelStorage.related(value)
        for target in targets { insert(model: target) }
        let objects = targets.compactMap { $0.storage.object }
        var touched: [NSManagedObject] = objects
        if case .toOne = property.kind {
            if let before = object.value(forKey: property.name) as? NSManagedObject { touched.append(before) }
            object.setValue(objects.first, forKey: property.name)
        } else {
            let before = (object.value(forKey: property.name) as? NSSet)?.allObjects as? [NSManagedObject] ?? []
            touched += before
            storage.order[property.name] = objects.map { ObjectIdentifier($0) }
            object.setValue(NSSet(array: objects), forKey: property.name)
        }
        // Core Data keeps the other side; its observers have to hear of it.
        if let back = storage.shape.inverse(of: property) {
            for other in touched { records[ObjectIdentifier(other)]?.model.storage.announce([back.name]) }
        }
    }

    func delete(model: any PersistentModel) {
        catchUp()
        let storage = model.storage
        guard storage.context === self, let object = storage.object, !storage.isDeleted else { return }
        let wasNew = object.isInserted
        let kept = storage.currentValues()
        storage.values = [:]
        if !wasNew { stayListed(records[ObjectIdentifier(object)]?.model ?? model, object) }
        store.delete(object)
        storage.isDeleted = true
        store.processPendingChanges()
        // What the delete took with it.
        for other in store.deletedObjects {
            records[ObjectIdentifier(other)]?.model.storage.isDeleted = true
        }
        if wasNew {
            // A store that took it in a save that then failed has to be told it is gone.
            if committed.inserted.contains(ObjectIdentifier(object)) { committed.orphaned.append(model) }
            storage.values = kept
            storage.detach()
            forget(object)
        }
        undo?.registerUndo(withTarget: self) { context in context.insert(model: model) }
        changed()
    }

    /// Relationships go on listing a deleted model until the save (asked Apple's).
    private func stayListed(_ model: any PersistentModel, _ object: NSManagedObject) {
        let storage = model.storage
        for property in storage.shape.properties {
            guard case .toOne = property.kind, let back = storage.shape.inverse(of: property),
                  case .toMany = back.kind,
                  let other = object.value(forKey: property.name) as? NSManagedObject,
                  let holder = records[ObjectIdentifier(other)]?.model
            else { continue }
            holder.storage.lingering[back.name, default: []].append(model)
        }
    }

    /// Deletes in the store at once, leaving other unsaved changes as they are (asked Apple's).
    func deleteAll<T: PersistentModel>(_ type: T.Type, where predicate: Predicate<T>?, includeSubclasses: Bool) throws {
        let apart = ModelContext(container)
        apart.autosaveEnabled = false
        apart.author = author
        var descriptor = FetchDescriptor<T>(predicate: predicate)
        descriptor.includePendingChanges = false
        let shape = ModelShape.of(type)
        for model in try apart.found(descriptor) where includeSubclasses || model.storage.shape === shape {
            apart.delete(model: model)
        }
        // What is about to go is read while this context's objects still have it.
        let going = Set(apart.store.deletedObjects.map(\.objectID))
        let leaving = values(of: store.registeredObjects.filter { going.contains($0.objectID) })
        try apart.save()
        // Models held here that are gone from the store now.
        for record in Array(records.values) {
            let storage = record.model.storage
            let kept = leaving[ObjectIdentifier(record.object)]
            guard !record.object.isInserted,
                  kept != nil || storage.shape.descends(from: shape) || record.object.isDeleted,
                  (try? apart.store.existingObject(with: record.object.objectID)) == nil
            else { continue }
            if let kept { storage.keep(kept) } else { storage.keepValues(firingFaults: false) }
            storage.detach()
            forget(record.object)
        }
        changed()
    }

    func rollBack() {
        catchUp()
        committed = CommittedChanges()
        var touched: [ModelStorage] = []
        for object in store.insertedObjects {
            guard let model = records[ObjectIdentifier(object)]?.model else { continue }
            model.storage.keepValues()
            model.storage.detach()
            forget(object)
        }
        // Apple's models go on showing the discarded values until they are fetched again.
        for object in store.updatedObjects {
            guard let storage = records[ObjectIdentifier(object)]?.model.storage else { continue }
            for property in storage.shape.properties where !property.kind.isRelationship {
                if let value = storage.read(property, from: object) { storage.unrefreshed[property.name] = value }
            }
            touched.append(storage)
        }
        for object in store.deletedObjects {
            guard let storage = records[ObjectIdentifier(object)]?.model.storage else { continue }
            storage.isDeleted = false
            touched.append(storage)
        }
        store.rollback()
        for record in records.values { record.model.storage.lingering = [:] }
        for storage in touched { storage.announceAll() }
        undo?.removeAllActions(withTarget: self)
        changed()
    }

    /// The store was emptied under the context's feet.
    func forgetEverything() {
        for record in Array(records.values) {
            record.model.storage.keepValues(firingFaults: false)
            record.model.storage.detach()
            forget(record.object)
        }
        records = [:]
        aliases = [:]
        committed = CommittedChanges()
        store.reset()
        changed()
    }

    /// Tells listeners of a change and, with autosave on, saves when the run loop comes round.
    func changed() {
        NotificationCenter.default.post(name: .modelContextChanged, object: self)
        if autosaveEnabled && store.hasChanges { scheduleSave() }
    }

    /// Saves later where the context works: on its actor's queue, or on the main thread when the work is there.
    ///
    /// A context worked with on any other thread is left alone, as it must not be saved from another one.
    func scheduleSave() {
        guard !saveScheduled, let queue = saveQueue ?? (Thread.isMainThread ? DispatchQueue.main : nil) else { return }
        saveScheduled = true
        queue.async {
            self.saveScheduled = false
            if self.autosaveEnabled { try? self.save() }
        }
    }
}
