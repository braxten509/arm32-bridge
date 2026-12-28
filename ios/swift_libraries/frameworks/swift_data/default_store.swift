// SwiftData's own store as an app sees it, when it uses it directly or wraps it in one of its own.
//
// Used by apps; containers open `ModelConfiguration`s through Core Data without it.
// Uses a container and contexts of its own over the configuration's file.
//
// Main parts, in order: the store, searching, saving, cached values and history.

import Foundation

public final class DefaultStore: DataStore, DataStoreBatching {
    public typealias Configuration = ModelConfiguration
    public typealias Snapshot = DefaultSnapshot

    public final let name: String
    public final let schema: Schema
    public final let configuration: ModelConfiguration
    private let container: ModelContainer
    private var states: [UUID: ModelContext] = [:]
    private let lock = NSLock()

    public convenience init(
        _ configuration: ModelConfiguration, migrationPlan: (any SchemaMigrationPlan.Type)? = nil
    ) throws {
        let schema = configuration.schema ?? Schema()
        let container = try ModelContainer(for: schema, migrationPlan: migrationPlan, configurations: [configuration])
        self.init(configuration, schema, container)
    }

    private init(_ configuration: ModelConfiguration, _ schema: Schema, _ container: ModelContainer) {
        self.configuration = configuration
        self.schema = schema
        self.container = container
        name = configuration.name
    }

    public final var identifier: String {
        container.storeIdentifier(forConfigurationNamed: name) ?? name
    }

    public final func erase() throws {
        try container.erase()
    }

    private func context(for state: EditingState) -> ModelContext {
        lock.lock()
        defer { lock.unlock() }
        if let known = states[state.id] { return known }
        let made = ModelContext(container)
        made.autosaveEnabled = false
        states[state.id] = made
        return made
    }

    public final func initializeState(for editingState: EditingState) {
        context(for: editingState).author = editingState.author
    }

    public final func invalidateState(for editingState: EditingState) {
        lock.lock()
        defer { lock.unlock() }
        states[editingState.id] = nil
    }

    private func snapshot<Model: PersistentModel>(
        of model: Model, related: inout [PersistentIdentifier: any BackingData]
    ) -> DefaultSnapshot {
        DefaultSnapshot(from: model.persistentBackingData, relatedBackingDatas: &related)
    }

    public final func fetch<T>(_ request: DataStoreFetchRequest<T>) throws
        -> DataStoreFetchResult<T, DefaultStore.Snapshot> where T: PersistentModel {
        let models = try context(for: request.editingState).fetch(request.descriptor)
        var related: [PersistentIdentifier: any BackingData] = [:]
        let snapshots = models.map { snapshot(of: $0, related: &related) }
        var further: [PersistentIdentifier: any BackingData] = [:]
        var relatedSnapshots: [PersistentIdentifier: DefaultSnapshot] = [:]
        for (identifier, data) in related {
            relatedSnapshots[identifier] = DefaultSnapshot(from: data, relatedBackingDatas: &further)
        }
        return DataStoreFetchResult(
            descriptor: request.descriptor, fetchedSnapshots: snapshots, relatedSnapshots: relatedSnapshots)
    }

    public final func fetchCount<T>(_ request: DataStoreFetchRequest<T>) throws -> Int where T: PersistentModel {
        try context(for: request.editingState).fetchCount(request.descriptor)
    }

    public final func fetchIdentifiers<T>(_ request: DataStoreFetchRequest<T>) throws -> [PersistentIdentifier]
    where T: PersistentModel {
        try context(for: request.editingState).fetch(request.descriptor).map(\.persistentModelID)
    }

    public final func delete<T>(_ request: DataStoreBatchDeleteRequest<T>) throws where T: PersistentModel {
        try context(for: request.editingState).delete(
            model: T.self, where: request.predicate, includeSubclasses: request.includeSubclasses)
    }

    private func make<Model: PersistentModel>(_ type: Model.Type) -> any PersistentModel {
        let data = ModelBackingData<Model>(for: type)
        let model = Model(backingData: data)
        data.storage.adopt(model)
        return model
    }

    public final func save(_ request: DataStoreSaveChangesRequest<DefaultStore.Snapshot>) throws
        -> DataStoreSaveChangesResult<DefaultStore.Snapshot> {
        let context = self.context(for: request.editingState)
        var made: [PersistentIdentifier: any PersistentModel] = [:]
        for snapshot in request.inserted {
            let identifier = snapshot.persistentIdentifier
            guard let type = container.core.modelType(named: identifier.entityName) else {
                throw SwiftDataError.unknownSchema
            }
            let model = make(type)
            _ = SnapshotApplying.apply(snapshot, to: DefaultSnapshot.backing(of: model))
            made[identifier] = model
        }
        for model in made.values { context.insert(model: model) }
        for snapshot in request.updated {
            if let model = context.lookUp(snapshot.persistentIdentifier) {
                _ = SnapshotApplying.apply(snapshot, to: DefaultSnapshot.backing(of: model))
            }
        }
        for snapshot in request.inserted + request.updated {
            guard let model = made[snapshot.persistentIdentifier] ?? context.lookUp(snapshot.persistentIdentifier)
            else { continue }
            connect(model, snapshot, made: made, in: context)
        }
        for snapshot in request.deleted {
            if let model = context.lookUp(snapshot.persistentIdentifier) { context.delete(model: model) }
        }
        try context.save()
        var remapped: [PersistentIdentifier: PersistentIdentifier] = [:]
        for (temporary, model) in made { remapped[temporary] = model.persistentModelID }
        return DataStoreSaveChangesResult(for: identifier, remappedIdentifiers: remapped)
    }

    private func connect(
        _ model: any PersistentModel, _ snapshot: DefaultSnapshot, made: [PersistentIdentifier: any PersistentModel],
        in context: ModelContext
    ) {
        let storage = model.storage
        for property in storage.shape.properties where property.kind.isRelationship {
            guard let raw = snapshot.values[property.name] else { continue }
            let named = (raw as? [PersistentIdentifier]) ?? (raw as? PersistentIdentifier).map { [$0] } ?? []
            let others = named.compactMap { made[$0] ?? context.lookUp($0) }
            if case .toOne = property.kind {
                context.write(others.first as Any, to: property, of: storage)
            } else if let list = property.type as? any ModelListType.Type {
                context.write(list.make(others), to: property, of: storage)
            }
        }
    }

    public final func cachedSnapshots(for persistentIdentifiers: [PersistentIdentifier], editingState: EditingState)
        throws -> [PersistentIdentifier: DefaultStore.Snapshot] {
        let context = self.context(for: editingState)
        var related: [PersistentIdentifier: any BackingData] = [:]
        var found: [PersistentIdentifier: DefaultSnapshot] = [:]
        for identifier in persistentIdentifiers {
            if let model = context.aliases[identifier] { found[identifier] = snapshot(of: model, related: &related) }
        }
        return found
    }
}

extension DefaultStore: HistoryProviding {
    public static var historyType: DefaultHistoryTransaction.Type { DefaultHistoryTransaction.self }
    public typealias HistoryType = DefaultHistoryTransaction
    public typealias TokenType = DefaultHistoryToken

    public final func fetchHistory(_ descriptor: HistoryDescriptor<DefaultHistoryTransaction>) throws
        -> [DefaultHistoryTransaction] {
        try context(for: EditingState()).fetchHistory(descriptor)
    }

    public final func deleteHistory(_ descriptor: HistoryDescriptor<DefaultHistoryTransaction>) throws {
        try context(for: EditingState()).deleteHistory(descriptor)
    }
}
