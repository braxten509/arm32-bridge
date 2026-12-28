// A context: the models an app works with, over one Core Data context.
//
// Used by apps, the model actors and the SwiftUI layer.
// Uses context_changes.swift for inserting and saving and context_fetching.swift for searching.
//
// Main parts, in order: state, the public calls, finding models and the registry.

import Foundation
import CoreData

public class ModelContext: Equatable, SendableMetatype {
    let owner: ContainerCore
    /// The container this context was made from; the main context holds none, as that container holds it.
    private let held: ModelContainer?
    let store: NSManagedObjectContext
    let isMain: Bool
    /// Every model this context holds, by the object that stands for it.
    var records: [ObjectIdentifier: (object: NSManagedObject, model: any PersistentModel)] = [:]
    /// Models by every identifier they have had here.
    var aliases: [PersistentIdentifier: any PersistentModel] = [:]
    var undo: UndoManager?
    private var autosaves = true
    var editing = EditingState()
    var saveScheduled = false
    /// The queue a model actor's context works on; nil for one of the main thread or of nobody's known queue.
    var saveQueue: DispatchQueue?
    var isReplaying = false
    let news = ContextNews()
    /// What an app's own store has taken and Core Data has not saved yet.
    var committed = CommittedChanges()

    /// Designated, as Apple declares it: apps call the form that fills an object they made themselves.
    public init(_ container: ModelContainer) {
        owner = container.core
        held = container
        isMain = false
        store = ModelContext.working(with: container, .privateQueueConcurrencyType)
        owner.join(self)
    }

    /// A container's main context.
    init(mainOf container: ModelContainer) {
        owner = container.core
        held = nil
        isMain = true
        store = ModelContext.working(with: container, .mainQueueConcurrencyType)
        owner.join(self)
    }

    private static func working(
        with container: ModelContainer, _ concurrency: NSManagedObjectContextConcurrencyType
    ) -> NSManagedObjectContext {
        let store = NSManagedObjectContext(concurrencyType: concurrency)
        store.persistentStoreCoordinator = container.coordinator
        store.mergePolicy = NSMergePolicy(merge: .mergeByPropertyObjectTrumpMergePolicyType)
        store.automaticallyMergesChangesFromParent = true
        return store
    }

    public var author: String? {
        get { store.transactionAuthor }
        set {
            store.transactionAuthor = newValue
            editing.author = newValue
        }
    }

    public var undoManager: UndoManager? {
        get { undo }
        set { undo = newValue }
    }

    public var insertedModelsArray: [any PersistentModel] {
        catchUp()
        return models(of: store.insertedObjects)
    }

    public var changedModelsArray: [any PersistentModel] {
        catchUp()
        return models(of: store.updatedObjects)
    }

    public var deletedModelsArray: [any PersistentModel] {
        catchUp()
        return models(of: store.deletedObjects)
    }

    public var editingState: EditingState {
        get { editing }
        set { editing = newValue }
    }

    public var container: ModelContainer { held ?? owner.handle() }

    public var autosaveEnabled: Bool {
        get { autosaves }
        set {
            autosaves = newValue
            if newValue && store.hasChanges { scheduleSave() }
        }
    }

    public static func == (lhs: ModelContext, rhs: ModelContext) -> Bool {
        lhs === rhs
    }

    public var hasChanges: Bool {
        catchUp()
        return store.hasChanges || !committed.orphaned.isEmpty
    }

    public func model(for persistentModelID: PersistentIdentifier) -> any PersistentModel {
        if let found = lookUp(persistentModelID) { return found }
        fatalError("No model has the identifier \(persistentModelID.id.address)")
    }

    public func registeredModel<T>(for persistentModelID: PersistentIdentifier) -> T? where T: PersistentModel {
        catchUp()
        if let known = aliases[persistentModelID] { return known as? T }
        guard let name = objectName(of: persistentModelID), let object = store.registeredObject(for: name) else {
            return nil
        }
        return records[ObjectIdentifier(object)]?.model as? T
    }

    public func insert<T>(_ model: T) where T: PersistentModel {
        insert(model: model)
    }

    public func rollback() {
        rollBack()
    }

    public func processPendingChanges() {
        store.processPendingChanges()
    }

    public func delete<T>(model: T.Type, where predicate: Predicate<T>? = nil, includeSubclasses: Bool = true) throws
    where T: PersistentModel {
        try deleteAll(model, where: predicate, includeSubclasses: includeSubclasses)
    }

    public func delete<T>(_ model: T) where T: PersistentModel {
        delete(model: model)
    }

    /// Runs the block and saves; when the block throws, its changes stay unsaved (asked Apple's).
    public func transaction(block: () throws -> Void) throws {
        try block()
        try save()
    }

    public func save() throws {
        try saveChanges()
    }

    public func enumerate<T>(
        _ fetch: FetchDescriptor<T>, batchSize: Int = 5000, allowEscapingMutations: Bool = false,
        block: (_ model: T) throws -> Void
    ) throws where T: PersistentModel {
        for model in try found(fetch) { try block(model) }
    }

    public func fetch<T>(_ descriptor: FetchDescriptor<T>) throws -> [T] where T: PersistentModel {
        try found(descriptor)
    }

    public func fetchCount<T>(_ descriptor: FetchDescriptor<T>) throws -> Int where T: PersistentModel {
        try count(descriptor)
    }

    public func fetch<T>(_ descriptor: FetchDescriptor<T>, batchSize: Int) throws -> FetchResultsCollection<T>
    where T: PersistentModel {
        if descriptor.includePendingChanges { throw SwiftDataError.includePendingChangesWithBatchSize }
        return FetchResultsCollection(try found(descriptor))
    }

    public func fetchIdentifiers<T>(_ descriptor: FetchDescriptor<T>) throws -> [PersistentIdentifier]
    where T: PersistentModel {
        try identifiers(descriptor)
    }

    public func fetchIdentifiers<T>(_ descriptor: FetchDescriptor<T>, batchSize: Int) throws
        -> FetchResultsCollection<PersistentIdentifier> where T: PersistentModel {
        if descriptor.includePendingChanges { throw SwiftDataError.includePendingChangesWithBatchSize }
        return FetchResultsCollection(try identifiers(descriptor))
    }

    public static let willSave = Notification.Name("ModelContextWillSave")
    public static let didSave = Notification.Name("ModelContextDidSave")

    public enum NotificationKey: String {
        case queryGeneration = "newQueryGeneration"
        case invalidatedAllIdentifiers = "invalidatedAll"
        case insertedIdentifiers = "inserted"
        case updatedIdentifiers = "updated"
        case deletedIdentifiers = "deleted"
        case historyTokens
    }

    public func fetchHistory<T>(_ descriptor: HistoryDescriptor<T>) throws -> [T] where T: HistoryTransaction {
        try history(descriptor)
    }

    public func deleteHistory<T>(_ descriptor: HistoryDescriptor<T>) throws where T: HistoryTransaction {
        try removeHistory(descriptor)
    }

    // MARK: - Finding models

    func models(of objects: Set<NSManagedObject>) -> [any PersistentModel] {
        objects.compactMap { records[ObjectIdentifier($0)]?.model }
    }

    /// The model an object stands for, made when the context has not met it yet.
    func model(holding object: NSManagedObject) -> (any PersistentModel)? {
        if let known = records[ObjectIdentifier(object)] { return known.model }
        guard let name = object.entity.name, let type = owner.modelType(named: name) else { return nil }
        let identifier = owner.identifier(of: object.objectID)
        let model = make(type, object, identifier)
        register(object, model)
        return model
    }

    private func make<Model: PersistentModel>(
        _ type: Model.Type, _ object: NSManagedObject, _ identifier: PersistentIdentifier
    ) -> any PersistentModel {
        let data = ModelBackingData<Model>(for: type)
        data.storage.object = object
        data.storage.context = self
        data.storage.identifier = identifier
        let model = Model(backingData: data)
        data.storage.adopt(model)
        return model
    }

    func register(_ object: NSManagedObject, _ model: any PersistentModel) {
        records[ObjectIdentifier(object)] = (object, model)
        alias(model, for: model.storage.requireIdentifier())
    }

    func alias(_ model: any PersistentModel, for identifier: PersistentIdentifier) {
        aliases[identifier] = model
        if !model.storage.knownAs.contains(identifier) { model.storage.knownAs.append(identifier) }
    }

    /// Drops an object's models with every identifier they were known by here.
    func forget(_ object: NSManagedObject) {
        guard let record = records.removeValue(forKey: ObjectIdentifier(object)) else { return }
        for model in [record.model] + record.model.storage.twins {
            for identifier in model.storage.knownAs where aliases[identifier].map({ $0 === model }) == true {
                aliases[identifier] = nil
            }
            model.storage.knownAs = []
        }
        record.model.storage.twins = []
    }

    func objectName(of identifier: PersistentIdentifier) -> NSManagedObjectID? {
        if let custom = owner.objectName(of: identifier) { return custom }
        guard !identifier.isTemporary, let address = URL(string: identifier.id.address) else { return nil }
        return owner.coordinator.managedObjectID(forURIRepresentation: address)
    }

    func lookUp(_ identifier: PersistentIdentifier) -> (any PersistentModel)? {
        catchUp()
        if let known = aliases[identifier] { return known }
        guard let name = objectName(of: identifier) else { return nil }
        if let object = store.registeredObject(for: name) { return model(holding: object) }
        guard let object = try? store.existingObject(with: name) else { return nil }
        return model(holding: object)
    }
}

@available(*, unavailable, message: "contexts cannot be shared across concurrency contexts")
extension ModelContext: @unchecked Sendable {}
