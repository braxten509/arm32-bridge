// What a container and its contexts share: the stores, the schema's types and who is listening.
//
// Used by model_container.swift, the contexts and custom_stores.swift.
// Uses Core Data's coordinator.
//
// Main parts, in order: state, the container and its contexts, news between contexts, and names and identifiers.
//
// The main context holds this and not the container, which holds that context: so a container an app lets go
// of goes, and its stores are closed once nobody has its main context either.

import Foundation
import CoreData

private struct WeakContext {
    weak var context: ModelContext?
}

final class ContainerCore: @unchecked Sendable {
    let schema: Schema
    let migrationPlan: (any SchemaMigrationPlan.Type)?
    let coordinator: NSPersistentStoreCoordinator
    let custom: [any StoreBinding]
    var settings: Set<ModelConfiguration>
    private let types: [String: any PersistentModel.Type]
    private let lock = NSRecursiveLock()
    private var contexts: [WeakContext] = []
    weak var current: ModelContainer?
    weak var main: ModelContext?
    /// Which object of the working store stands for an identifier of an app's own store, and back.
    private var customObjects: [PersistentIdentifier: NSManagedObjectID] = [:]
    private var customIdentifiers: [NSManagedObjectID: PersistentIdentifier] = [:]

    init(_ opened: OpenedStores, plan: (any SchemaMigrationPlan.Type)?, settings: Set<ModelConfiguration>) {
        schema = opened.schema
        migrationPlan = plan
        coordinator = opened.coordinator
        custom = opened.custom
        types = opened.types
        self.settings = settings
    }

    deinit {
        for store in coordinator.persistentStores { try? coordinator.remove(store) }
    }

    /// The container the app made, or one like it when the app has let that one go.
    func handle() -> ModelContainer {
        lock.lock()
        defer { lock.unlock() }
        if let current { return current }
        return ModelContainer(self)
    }

    func join(_ context: ModelContext) {
        lock.lock()
        defer { lock.unlock() }
        contexts.removeAll { $0.context == nil }
        contexts.append(WeakContext(context: context))
    }

    private var alive: [ModelContext] {
        lock.lock()
        defer { lock.unlock() }
        return contexts.compactMap(\.context)
    }

    // MARK: - News between contexts

    /// Core Data has merged the save into the other contexts; their models' watchers hear of it where they work.
    func tellOthers(than saving: ModelContext, changed: [PersistentIdentifier]) {
        for other in alive where other !== saving { other.hear(changed: changed) }
    }

    /// The stores were emptied under every context's feet.
    func forgetEverything() {
        lock.lock()
        customObjects = [:]
        customIdentifiers = [:]
        lock.unlock()
        for context in alive { context.hearEmptied() }
    }

    // MARK: - Names and identifiers

    func store(named name: String) -> NSPersistentStore? {
        let stores = coordinator.persistentStores
        if stores.count == 1 { return stores.first }
        if let found = stores.first(where: { $0.configurationName == name }) { return found }
        // Configurations at one place became one store, under the first one's name.
        guard let setting = settings.first(where: { $0.name == name && !$0.isStoredInMemoryOnly }) else { return nil }
        let place = setting.url.standardizedFileURL.path
        return stores.first { $0.url?.standardizedFileURL.path == place }
    }

    func configurationName(forStoreIdentifier identifier: String) -> String? {
        guard let store = coordinator.persistentStores.first(where: { $0.identifier == identifier }) else {
            return custom.first { $0.identifier == identifier }?.name
        }
        let place = store.url?.standardizedFileURL.path
        let there = settings.filter { !$0.isStoredInMemoryOnly && $0.url.standardizedFileURL.path == place }
        if let same = there.first(where: { $0.name == store.configurationName }) { return same.name }
        if let any = there.first { return any.name }
        return settings.first { $0.name == store.configurationName }?.name ?? settings.first?.name
    }

    func entity(named name: String) -> NSEntityDescription? {
        coordinator.managedObjectModel.entitiesByName[name]
    }

    func modelType(named name: String) -> (any PersistentModel.Type)? {
        types[name]
    }

    func identifier(of object: NSManagedObjectID) -> PersistentIdentifier {
        lock.lock()
        defer { lock.unlock() }
        return customIdentifiers[object] ?? PersistentIdentifier.saved(object)
    }

    func objectName(of identifier: PersistentIdentifier) -> NSManagedObjectID? {
        lock.lock()
        defer { lock.unlock() }
        return customObjects[identifier]
    }

    func connect(_ identifier: PersistentIdentifier, _ object: NSManagedObjectID) {
        lock.lock()
        defer { lock.unlock() }
        customObjects[identifier] = object
        customIdentifiers[object] = identifier
    }
}
