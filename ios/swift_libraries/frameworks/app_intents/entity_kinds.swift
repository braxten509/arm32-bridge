// Kinds of entity with something extra: files, ones that travel between devices, one of a kind, and passing ones.
//
// Used by apps' entities.
// Uses the entities and queries in `app_entities.swift`.
//
// Main parts, in order: passing entities, file entities, synced ids, one of a kind, and who else may see one.

import Foundation
import UniformTypeIdentifiers

extension TransientAppEntity {
    /// One id for every value of the type: a passing entity is never looked up again.
    public var id: UUID {
        var bytes = [UInt8](repeating: 0, count: 16)
        for (place, byte) in Self.persistentIdentifier.utf8.enumerated() { bytes[place % 16] &+= byte }
        return bytes.withUnsafeBufferPointer { NSUUID(uuidBytes: $0.baseAddress!) as UUID }
    }

    public static var defaultQuery: _TransientAppEntityQuery<Self> { _TransientAppEntityQuery() }
}

public struct _TransientAppEntityQuery<Entity>: EntityQuery where Entity: TransientAppEntity {
    public typealias DefaultValue = [Entity]
    public typealias Result = [Entity]

    public init() {}

    public func entities(for identifiers: [Entity.ID]) async throws -> [Entity] { [] }
}

/// A passing entity that a language model on the phone could be asked to make. This phone has no such model.
public protocol GenerableEntity: TransientAppEntity {}

public protocol FileEntity: AppEntity where ID == FileEntityIdentifier {
    static var supportedContentTypes: [UTType] { get }
}

public struct FileEntityIdentifier: Sendable, Hashable, Equatable, Codable {
    /// A file on disk, or a file not saved yet under a name of the app's own.
    private var url: URL?
    private var draftName: String?

    private init(url: URL?, draftName: String?) {
        self.url = url
        self.draftName = draftName
    }

    public static func file(url: URL) throws -> FileEntityIdentifier {
        guard url.isFileURL else { throw CocoaError(.fileReadUnsupportedScheme) }
        return FileEntityIdentifier(url: url.standardizedFileURL, draftName: nil)
    }

    public static func draft(identifier: String) -> FileEntityIdentifier {
        FileEntityIdentifier(url: nil, draftName: identifier)
    }

    public var fileURL: URL? {
        get async throws { url }
    }

    public var draftIdentifier: String? { draftName }

    public var isDraft: Bool { draftName != nil }
}

extension FileEntityIdentifier: EntityIdentifierConvertible {
    public static func entityIdentifier(for entityIdentifierString: String) -> FileEntityIdentifier? {
        if entityIdentifierString.hasPrefix("draft:") {
            return .draft(identifier: String(entityIdentifierString.dropFirst(6)))
        }
        guard let url = URL(string: entityIdentifierString), url.isFileURL else { return nil }
        return FileEntityIdentifier(url: url, draftName: nil)
    }

    public var entityIdentifierString: String {
        if let draftName { return "draft:" + draftName }
        return url?.absoluteString ?? ""
    }
}

public protocol SyncableEntity: AppEntity {}

public struct SyncableEntityIdentifier<LocalID, StableID>: Sendable
where LocalID: EntityIdentifierConvertible & Sendable, StableID: EntityIdentifierConvertible & Sendable {
    public let local: LocalID?
    public let stable: StableID?

    public init(local: LocalID, stable: StableID) {
        self.local = local
        self.stable = stable
    }

    init(oneOrBoth local: LocalID?, _ stable: StableID?) {
        self.local = local
        self.stable = stable
    }
}

extension SyncableEntityIdentifier: Equatable {
    public static func == (a: SyncableEntityIdentifier, b: SyncableEntityIdentifier) -> Bool {
        a.entityIdentifierString == b.entityIdentifierString
    }
}

extension SyncableEntityIdentifier: Hashable {
    public func hash(into hasher: inout Hasher) { hasher.combine(entityIdentifierString) }
}

extension SyncableEntityIdentifier: EntityIdentifierConvertible {
    public var entityIdentifierString: String {
        let parts = [local?.entityIdentifierString ?? "", stable?.entityIdentifierString ?? ""]
        return String(decoding: (try? JSONEncoder().encode(parts)) ?? Data(), as: UTF8.self)
    }

    public static func entityIdentifier(for string: String) -> SyncableEntityIdentifier<LocalID, StableID>? {
        guard let parts = try? JSONDecoder().decode([String].self, from: Data(string.utf8)), parts.count == 2
        else { return nil }
        let local = LocalID.entityIdentifier(for: parts[0])
        let stable = StableID.entityIdentifier(for: parts[1])
        if local == nil && stable == nil { return nil }
        return SyncableEntityIdentifier(oneOrBoth: local, stable)
    }
}

extension SyncableEntityIdentifier: CustomStringConvertible {
    public var description: String { entityIdentifierString }
}

extension SyncableEntityIdentifier where LocalID == StableID {
    public init(id: LocalID) { self.init(local: id, stable: id) }
}

public protocol UniqueAppEntity: AppEntity where DefaultQuery: UniqueAppEntityQuery {}

extension UniqueAppEntity {
    public var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: Self.typeDisplayRepresentation.name)
    }
}

extension UniqueAppEntity where ID == String {
    public var id: String { Self.persistentIdentifier }
}

public protocol UniqueAppEntityQuery: EnumerableEntityQuery where Entity: UniqueAppEntity {
    associatedtype Unique where Entity == Unique

    func uniqueEntity() async throws -> Unique
}

extension UniqueAppEntityQuery {
    public func entities(for identifiers: [Unique.ID]) async throws -> [Unique] {
        let one = try await uniqueEntity()
        return identifiers.contains(one.id) ? [one] : []
    }

    public func suggestedEntities() async throws -> [Unique] { [try await uniqueEntity()] }

    public func allEntities() async throws -> [Unique] { [try await uniqueEntity()] }
}

public struct UniqueAppEntityProvider<Entity>: UniqueAppEntityQuery where Entity: UniqueAppEntity {
    public typealias DefaultValue = [Entity]
    public typealias Result = [Entity]
    public typealias Unique = Entity

    private let provider: (@Sendable () async throws -> Entity)?

    public init() { provider = nil }

    public init(_ provider: @escaping @Sendable () async throws -> Entity) { self.provider = provider }

    public func uniqueEntity() async throws -> Entity {
        guard let provider else { throw AppIntentError.Unrecoverable.entityNotFound }
        return try await provider()
    }
}

public struct EntityOwnership: OptionSet, Sendable {
    public let rawValue: Int

    public init(rawValue: Int) { self.rawValue = rawValue }

    public static let unknown = EntityOwnership(rawValue: 1)
    public static let shared = EntityOwnership(rawValue: 2)
    public static let `public` = EntityOwnership(rawValue: 4)
}

public protocol OwnershipProvidingEntity: AppEntity {
    var ownership: EntityOwnership { get }
}
