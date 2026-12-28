// Opens a container's stores: the Core Data model, a file for each configuration and the working stores.
//
// Used by model_container.swift.
// Uses managed_model.swift, migration.swift and custom_stores.swift.
//
// Main parts, in order: what opening gives, checking the configurations, and adding each store.

import Foundation
import CoreData

struct OpenedStores {
    let schema: Schema
    let coordinator: NSPersistentStoreCoordinator
    let custom: [any StoreBinding]
    let types: [String: any PersistentModel.Type]
}

enum StoreOpening {
    static func open(
        _ given: Schema, plan: (any SchemaMigrationPlan.Type)?, standard: [ModelConfiguration],
        custom: [any DataStoreConfiguration]
    ) throws -> OpenedStores {
        let standard = sharingPlaces(standard)
        let brought: [any DataStoreConfiguration] = standard.map { $0 as any DataStoreConfiguration } + custom
        // Apple's opens configurations of one name at different places too.
        for configuration in brought { try configuration.validate() }

        // A container made without types takes those of its configurations.
        var schema = given
        if schema.modelTypes.isEmpty {
            let inside = brought.compactMap(\.schema).flatMap(\.modelTypes)
            if !inside.isEmpty { schema = Schema(inside, version: given.version) }
        }
        let types = Dictionary(
            schema.modelTypes.map { (ModelShape.of($0).name, $0) }, uniquingKeysWith: { first, _ in first })

        let model = ManagedModelBuilder.model(for: schema)
        let several = brought.count > 1
        if several { try divide(model, among: brought) }
        let coordinator = NSPersistentStoreCoordinator(managedObjectModel: model)

        for configuration in standard {
            let part = several ? configuration.name : nil
            if configuration.isStoredInMemoryOnly {
                // Apple's can't open a read-only store in memory either.
                if !configuration.allowsSave { throw SwiftDataError.loadIssueModelContainer }
                do {
                    try coordinator.addPersistentStore(
                        ofType: NSInMemoryStoreType, configurationName: part, at: nil, options: nil)
                } catch {
                    throw SwiftDataError.loadIssueModelContainer
                }
                continue
            }
            try? FileManager.default.createDirectory(
                at: configuration.url.deletingLastPathComponent(), withIntermediateDirectories: true)
            if let plan { try Migration.run(plan, to: schema, at: configuration.url) }
            let options: [AnyHashable: Any] = [
                NSMigratePersistentStoresAutomaticallyOption: true,
                NSInferMappingModelAutomaticallyOption: true,
                NSPersistentHistoryTrackingKey: true,
                NSReadOnlyPersistentStoreOption: !configuration.allowsSave,
            ]
            do {
                try coordinator.addPersistentStore(
                    ofType: NSSQLiteStoreType, configurationName: part, at: configuration.url, options: options)
            } catch {
                throw SwiftDataError.loadIssueModelContainer
            }
        }

        var bindings: [any StoreBinding] = []
        for configuration in custom {
            // The models of an app's own store live in memory while they are worked with.
            try coordinator.addPersistentStore(
                ofType: NSInMemoryStoreType, configurationName: several ? configuration.name : nil, at: nil,
                options: nil)
            let entities = (configuration.schema ?? schema).entities.map(\.name)
            bindings.append(try makeBinding(configuration, plan: plan, entities: Set(entities)))
        }
        return OpenedStores(schema: schema, coordinator: coordinator, custom: bindings, types: types)
    }

    /// Configurations at one place are one store (Apple's opens two there), which takes the models of all.
    private static func sharingPlaces(_ configurations: [ModelConfiguration]) -> [ModelConfiguration] {
        var places: [String: Int] = [:]
        var kept: [ModelConfiguration] = []
        for configuration in configurations {
            // Stores in memory have no place; those of one name are the same one.
            let place = configuration.isStoredInMemoryOnly
                ? "memory " + configuration.name : "file " + configuration.url.standardizedFileURL.path
            guard let known = places[place] else {
                places[place] = kept.count
                kept.append(configuration)
                continue
            }
            if let first = kept[known].schema, let second = configuration.schema {
                let added = second.modelTypes.filter { type in
                    !first.modelTypes.contains { ObjectIdentifier($0) == ObjectIdentifier(type) }
                }
                if !added.isEmpty { kept[known].schema = Schema(first.modelTypes + added, version: first.version) }
            } else {
                kept[known].schema = nil
            }
        }
        return kept
    }

    /// Gives every configuration its own entities; one without a schema takes those no other names.
    private static func divide(
        _ model: NSManagedObjectModel, among configurations: [any DataStoreConfiguration]
    ) throws {
        var claimed: Set<String> = []
        for configuration in configurations {
            for entity in configuration.schema?.entities ?? [] {
                if model.entitiesByName[entity.name] == nil {
                    throw SwiftDataError.configurationSchemaNotFoundInContainerSchema
                }
                claimed.insert(entity.name)
            }
        }
        // Configurations of one name, at different places, share what Core Data knows under it.
        var named: [String: [NSEntityDescription]] = [:]
        for configuration in configurations {
            let entities: [NSEntityDescription]
            if let schema = configuration.schema {
                entities = schema.entities.compactMap { model.entitiesByName[$0.name] }
            } else {
                entities = model.entities.filter { !claimed.contains($0.name ?? "") }
            }
            let known = named[configuration.name] ?? []
            named[configuration.name] = known + entities.filter { entity in !known.contains { $0 === entity } }
        }
        for (name, entities) in named { model.setEntities(entities, forConfigurationName: name) }
    }

    private static func makeBinding<Configuration: DataStoreConfiguration>(
        _ configuration: Configuration, plan: (any SchemaMigrationPlan.Type)?, entities: Set<String>
    ) throws -> any StoreBinding {
        CustomStore(
            store: try Configuration.Store(configuration, migrationPlan: plan), name: configuration.name,
            entities: entities)
    }
}
