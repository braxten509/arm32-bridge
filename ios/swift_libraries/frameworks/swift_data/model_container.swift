// The container: an app's schema and its stores, from which contexts are made.
//
// Used by apps, contexts and the SwiftUI layer.
// Uses store_opening.swift to open the stores and container_core.swift for what contexts share.
//
// Main parts, in order: state, the public calls, making one, and emptying.

import Foundation
import CoreData

public class ModelContainer: Equatable, @unchecked Sendable {
    public final let schema: Schema
    public final let migrationPlan: (any SchemaMigrationPlan.Type)?
    let core: ContainerCore
    private var main: ModelContext?

    var coordinator: NSPersistentStoreCoordinator { core.coordinator }

    public var configurations: Set<ModelConfiguration> {
        get { core.settings }
        set { core.settings = newValue }
    }

    @MainActor public var mainContext: ModelContext {
        if let main { return main }
        let made = core.main ?? ModelContext(mainOf: self)
        main = made
        core.main = made
        return made
    }

    public func storeIdentifier(forConfigurationNamed name: String) -> String? {
        core.store(named: name)?.identifier
    }

    public func configurationName(forStoreIdentifier identifier: String) -> String? {
        core.configurationName(forStoreIdentifier: identifier)
    }

    public static func == (lhs: ModelContainer, rhs: ModelContainer) -> Bool {
        lhs === rhs
    }

    public convenience init(
        for forTypes: any PersistentModel.Type..., migrationPlan: (any SchemaMigrationPlan.Type)? = nil,
        configurations: ModelConfiguration...
    ) throws {
        try self.init(for: Schema(forTypes), migrationPlan: migrationPlan, configurations: configurations)
    }

    public convenience init(
        for givenSchema: Schema, migrationPlan: (any SchemaMigrationPlan.Type)? = nil,
        configurations: ModelConfiguration...
    ) throws {
        try self.init(for: givenSchema, migrationPlan: migrationPlan, configurations: configurations)
    }

    public init(
        for givenSchema: Schema, migrationPlan: (any SchemaMigrationPlan.Type)? = nil,
        configurations: [ModelConfiguration]
    ) throws {
        let given = configurations.isEmpty ? [ModelConfiguration(schema: givenSchema)] : configurations
        let opened = try StoreOpening.open(givenSchema, plan: migrationPlan, standard: given, custom: [])
        core = ContainerCore(opened, plan: migrationPlan, settings: Set(given))
        schema = opened.schema
        self.migrationPlan = migrationPlan
        core.current = self
    }

    public convenience init(
        for forTypes: any PersistentModel.Type..., configurations: any DataStoreConfiguration...
    ) throws {
        try self.init(for: Schema(forTypes), configurations: configurations)
    }

    public init(for givenSchema: Schema, configurations: [any DataStoreConfiguration]) throws {
        var standard = configurations.compactMap { $0 as? ModelConfiguration }
        let brought = configurations.filter { !($0 is ModelConfiguration) }
        if configurations.isEmpty { standard = [ModelConfiguration(schema: givenSchema)] }
        let opened = try StoreOpening.open(givenSchema, plan: nil, standard: standard, custom: brought)
        core = ContainerCore(opened, plan: nil, settings: Set(standard))
        schema = opened.schema
        migrationPlan = nil
        core.current = self
    }

    /// Another handle on stores that are open, for a context whose container the app has let go.
    init(_ core: ContainerCore) {
        self.core = core
        schema = core.schema
        migrationPlan = core.migrationPlan
        core.current = self
    }

    public func deleteAllData() {
        let apart = ModelContext(self)
        apart.autosaveEnabled = false
        for entity in coordinator.managedObjectModel.entities where entity.superentity == nil {
            guard let name = entity.name else { continue }
            let objects = (try? apart.store.fetch(NSFetchRequest<NSManagedObject>(entityName: name))) ?? []
            for object in objects where !object.isDeleted { apart.store.delete(object) }
        }
        try? apart.store.save()
        core.forgetEverything()
    }

    public func erase() throws {
        for store in coordinator.persistentStores where store.type == NSSQLiteStoreType {
            guard let url = store.url else { continue }
            let name = store.configurationName
            let options = store.options
            try coordinator.remove(store)
            try coordinator.destroyPersistentStore(at: url, ofType: NSSQLiteStoreType, options: nil)
            try coordinator.addPersistentStore(
                ofType: NSSQLiteStoreType, configurationName: name == "PF_DEFAULT_CONFIGURATION_NAME" ? nil : name,
                at: url, options: options)
        }
        for binding in core.custom { try binding.erase() }
        core.forgetEverything()
    }
}
