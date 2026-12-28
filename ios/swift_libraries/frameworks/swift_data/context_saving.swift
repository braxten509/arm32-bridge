// Saving a context: the stores, then what became of each model.
//
// Used by model_context.swift and context_changes.swift.
// Uses Core Data's save and custom_stores.swift for stores an app brings.
//
// Main parts, in order: saving, reading what is about to go, and inserts that claim one unique value.

import Foundation
import CoreData

/// What Core Data may take from an object while saving, read beforehand.
private struct Claim {
    let values: [String: Any]
    /// One search for each rule of uniqueness the object falls under, for the object that has its values.
    let searches: [NSFetchRequest<NSManagedObject>]
}

extension ModelContext {
    func saveChanges() throws {
        catchUp()
        guard store.hasChanges || !committed.orphaned.isEmpty else { return }
        let center = NotificationCenter.default
        center.post(name: ModelContext.willSave, object: self, userInfo: [:])
        store.processPendingChanges()
        let inserted = store.insertedObjects
        let updated = store.updatedObjects
        let deleted = store.deletedObjects
        let gone = deleted.map { records[ObjectIdentifier($0)]?.model.persistentModelID
            ?? owner.identifier(of: $0.objectID) }
        // Core Data empties a deleted object when it saves, so what its model keeps is read now.
        let leaving = values(of: deleted)
        let claimed = claims(of: inserted.union(updated))
        try owner.saveCustomStores(self, inserted: inserted, updated: updated, deleted: deleted)
        try store.save()
        committed = CommittedChanges()

        for object in deleted {
            let key = ObjectIdentifier(object)
            guard let storage = records[key]?.model.storage else { continue }
            storage.keep(leaving[key] ?? [:])
            storage.detach()
            storage.isDeleted = false
            forget(object)
        }
        // Two objects with one unique value are one now: the others have left the context.
        let dropped = inserted.union(updated).subtracting(deleted).filter { $0.managedObjectContext !== store }
        let winners = dropped.compactMap { join($0, claimed[ObjectIdentifier($0)]) }

        var added: [PersistentIdentifier] = []
        for object in inserted.subtracting(dropped) {
            guard let model = records[ObjectIdentifier(object)]?.model else { continue }
            let identifier = owner.identifier(of: object.objectID)
            model.storage.identifier = identifier
            alias(model, for: identifier)
            added.append(identifier)
        }
        var rewritten = updated.subtracting(dropped)
        rewritten.formUnion(winners.filter { !inserted.contains($0) })
        let changedIdentifiers = rewritten.map { records[ObjectIdentifier($0)]?.model.persistentModelID
            ?? owner.identifier(of: $0.objectID) }
        for record in records.values {
            record.model.storage.lingering = [:]
            record.model.storage.unrefreshed = [:]
        }
        for winner in winners { records[ObjectIdentifier(winner)]?.model.storage.announceAll() }
        let information: [String: Any] = [
            NotificationKey.insertedIdentifiers.rawValue: added,
            NotificationKey.updatedIdentifiers.rawValue: changedIdentifiers,
            NotificationKey.deletedIdentifiers.rawValue: gone,
        ]
        center.post(name: ModelContext.didSave, object: self, userInfo: information)
        owner.tellOthers(than: self, changed: changedIdentifiers)
        changed()
    }

    /// What the models of these objects hold. Reading one can meet another, which is read in turn.
    func values(of objects: Set<NSManagedObject>) -> [ObjectIdentifier: [String: Any]] {
        var found: [ObjectIdentifier: [String: Any]] = [:]
        var more = true
        while more {
            more = false
            for object in objects {
                let key = ObjectIdentifier(object)
                guard found[key] == nil, let model = records[key]?.model else { continue }
                found[key] = model.storage.currentValues()
                more = true
            }
        }
        return found
    }

    private func claims(of objects: Set<NSManagedObject>) -> [ObjectIdentifier: Claim] {
        var claims: [ObjectIdentifier: Claim] = [:]
        for object in objects {
            var searches: [NSFetchRequest<NSManagedObject>] = []
            var next: NSEntityDescription? = object.entity
            while let entity = next, let name = entity.name {
                for rule in entity.uniquenessConstraints {
                    let parts = rule.compactMap { ($0 as? String) ?? ($0 as? NSAttributeDescription)?.name }
                    let request = NSFetchRequest<NSManagedObject>(entityName: name)
                    request.predicate = NSCompoundPredicate(andPredicateWithSubpredicates: parts.map { part in
                        NSPredicate(format: "%K == %@", argumentArray: [part, object.value(forKey: part) ?? NSNull()])
                    })
                    searches.append(request)
                }
                next = entity.superentity
            }
            let key = ObjectIdentifier(object)
            if searches.isEmpty { continue }
            claims[key] = Claim(values: records[key]?.model.storage.currentValues() ?? [:], searches: searches)
        }
        return claims
    }

    /// Lets the model of a dropped object stand for the one Core Data kept, so both read the same values.
    ///
    /// It keeps the identifier it had: Apple's two models stay unequal.
    private func join(_ dropped: NSManagedObject, _ claim: Claim?) -> NSManagedObject? {
        guard let model = records.removeValue(forKey: ObjectIdentifier(dropped))?.model else { return nil }
        let found = claim?.searches.lazy.compactMap { try? self.store.fetch($0).first }.first
        guard let winner = found, let kept = self.model(holding: winner) else {
            model.storage.keep(claim?.values ?? [:])
            model.storage.detach()
            return nil
        }
        model.storage.object = winner
        kept.storage.twins.append(model)
        return winner
    }
}
