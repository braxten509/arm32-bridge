// Brings an old store up to the app's schema, stage by stage as its migration plan says.
//
// Used by store_opening.swift before a store is opened.
// Uses Core Data's model compatibility and its own inferred mapping.
//
// Main parts, in order: what an app declares, finding the store's version, and running the stages.

import Foundation
import CoreData

public protocol VersionedSchema: SendableMetatype {
    static var models: [any PersistentModel.Type] { get }
    static var versionIdentifier: Schema.Version { get }
}

public protocol SchemaMigrationPlan: SendableMetatype {
    static var schemas: [any VersionedSchema.Type] { get }
    static var stages: [MigrationStage] { get }
}

public enum MigrationStage: Sendable {
    case lightweight(fromVersion: any VersionedSchema.Type, toVersion: any VersionedSchema.Type)
    @preconcurrency case custom(
        fromVersion: any VersionedSchema.Type, toVersion: any VersionedSchema.Type,
        willMigrate: (@Sendable (_ context: ModelContext) throws -> Void)?,
        didMigrate: (@Sendable (_ context: ModelContext) throws -> Void)?)
}

enum Migration {
    static func run(_ plan: any SchemaMigrationPlan.Type, to schema: Schema, at url: URL) throws {
        guard FileManager.default.fileExists(atPath: url.path) else { return }
        let metadata = try NSPersistentStoreCoordinator.metadataForPersistentStore(
            ofType: NSSQLiteStoreType, at: url, options: nil)
        if fits(ManagedModelBuilder.model(for: schema), metadata) { return }
        let versions = plan.schemas
        guard let from = versions.lastIndex(where: { version in
            fits(ManagedModelBuilder.model(for: Schema(versionedSchema: version)), metadata)
        }) else { throw SwiftDataError.unknownSchema }
        let target = place(of: schema, among: versions)
        if from > target {
            // Apple's refuses to go back over a lightweight stage and leaves the store as it is; over a custom
            // stage it opens, as it does without a plan.
            let custom = (target..<from).contains { blocks(of: plan, from: versions[$0], to: versions[$0 + 1]) != nil }
            if custom { return }
            throw SwiftDataError.backwardMigration
        }
        for step in from..<target {
            try take(plan, from: versions[step], to: versions[step + 1], at: url)
        }
    }

    /// The version the app's schema is: the one laid out the same, else the one of its number or its models.
    private static func place(of schema: Schema, among versions: [any VersionedSchema.Type]) -> Int {
        let wanted = ManagedModelBuilder.model(for: schema).entityVersionHashesByName
        let same = versions.indices.filter { index in
            ManagedModelBuilder.model(for: Schema(versionedSchema: versions[index])).entityVersionHashesByName == wanted
        }
        if let found = same.last(where: { versions[$0].versionIdentifier == schema.version }) ?? same.last {
            return found
        }
        let names = Set(schema.entities.map(\.name))
        return versions.lastIndex { $0.versionIdentifier == schema.version }
            ?? versions.lastIndex { Set(Schema(versionedSchema: $0).entities.map(\.name)) == names }
            ?? versions.count - 1
    }

    private static func fits(_ model: NSManagedObjectModel, _ metadata: [String: Any]) -> Bool {
        model.isConfiguration(withName: nil, compatibleWithStoreMetadata: metadata)
    }

    private typealias Block = @Sendable (ModelContext) throws -> Void

    /// The blocks of the custom stage between two versions; nil when the step is lightweight.
    private static func blocks(
        of plan: any SchemaMigrationPlan.Type, from: any VersionedSchema.Type, to: any VersionedSchema.Type
    ) -> (before: Block?, after: Block?)? {
        for stage in plan.stages {
            if case .custom(let start, let end, let will, let did) = stage,
               ObjectIdentifier(start) == ObjectIdentifier(from), ObjectIdentifier(end) == ObjectIdentifier(to) {
                return (will, did)
            }
        }
        return nil
    }

    /// One step: the app's work on the old data, Core Data's change of layout, then its work on the new.
    ///
    /// A step with work of the app's is done on a copy that takes the store's place when it is through, so an
    /// app that ends in the middle of it leaves the step to be done again.
    private static func take(
        _ plan: any SchemaMigrationPlan.Type, from: any VersionedSchema.Type, to: any VersionedSchema.Type, at url: URL
    ) throws {
        let stage = blocks(of: plan, from: from, to: to)
        let before = stage?.before
        let after = stage?.after
        if before == nil && after == nil { return try work(Schema(versionedSchema: to), at: url, nil) }
        var refused = false
        try onCopy(of: url) { copy in
            if let before { try work(Schema(versionedSchema: from), at: copy, before) }
            // When the block on the new layout throws, Apple's keeps that layout and does not run it again.
            try work(Schema(versionedSchema: to), at: copy) { context in
                do { try after?(context) } catch { refused = true }
            }
        }
        if refused { throw SwiftDataError.loadIssueModelContainer }
    }

    private static func onCopy(of url: URL, _ change: (URL) throws -> Void) throws {
        // The copy keeps the file's name, which names the folder for large values beside it.
        let folder = url.deletingLastPathComponent().appendingPathComponent("." + url.lastPathComponent + ".migrating")
        let copy = folder.appendingPathComponent(url.lastPathComponent)
        let files = FileManager.default
        // What an app that ended in the middle left is of no use.
        try? files.removeItem(at: folder)
        try files.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? files.removeItem(at: folder) }
        let coordinator = NSPersistentStoreCoordinator(managedObjectModel: NSManagedObjectModel())
        try coordinator.replacePersistentStore(
            at: copy, destinationOptions: nil, withPersistentStoreFrom: url, sourceOptions: nil,
            ofType: NSSQLiteStoreType)
        try change(copy)
        try coordinator.replacePersistentStore(
            at: url, destinationOptions: nil, withPersistentStoreFrom: copy, sourceOptions: nil,
            ofType: NSSQLiteStoreType)
    }

    /// Opens the store with a schema, which changes its layout where needed, and runs the app's block.
    ///
    /// What the block changes without saving it is not kept, as with Apple's.
    private static func work(
        _ schema: Schema, at url: URL, _ block: ((ModelContext) throws -> Void)?
    ) throws {
        let container = try ModelContainer(
            for: schema, migrationPlan: nil, configurations: [ModelConfiguration(schema: schema, url: url)])
        // Closed before the file is moved, even when the block holds on to the context.
        defer {
            for store in container.coordinator.persistentStores { try? container.coordinator.remove(store) }
        }
        guard let block else { return }
        let context = ModelContext(container)
        context.autosaveEnabled = false
        try block(context)
    }
}
