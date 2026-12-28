// The name of one stored model, temporary until it is first saved.
//
// Used by models, contexts, snapshots and history.
// Uses Core Data's object identifiers.
//
// Main parts, in order: the identifier and its parts, comparing, coding, and making one.

import Foundation
import CoreData

public struct PersistentIdentifier: Hashable, Identifiable, Equatable, Comparable, Codable, Sendable {
    public let id: PersistentIdentifier.ID

    public struct ID: Hashable, Equatable, Sendable {
        let store: String?
        let entity: String
        let key: String
        let isTemporary: Bool

        public func hash(into hasher: inout Hasher) {
            hasher.combine(store)
            hasher.combine(entity)
            hasher.combine(key)
        }

        public static func == (lhs: PersistentIdentifier.ID, rhs: PersistentIdentifier.ID) -> Bool {
            lhs.store == rhs.store && lhs.entity == rhs.entity && lhs.key == rhs.key
        }

        public var hashValue: Int {
            var hasher = Hasher()
            hash(into: &hasher)
            return hasher.finalize()
        }

        var address: String {
            if isTemporary { return "x-swiftdata://\(entity)/\(key)" }
            return "x-coredata://\(store ?? "")/\(entity)/\(key)"
        }
    }

    public var entityName: String { id.entity }

    public var storeIdentifier: String? { id.store }

    public var isTemporary: Bool { id.isTemporary }

    init(store: String?, entity: String, key: String, isTemporary: Bool) {
        id = ID(store: store, entity: entity, key: key, isTemporary: isTemporary)
    }

    private enum OuterKeys: String, CodingKey {
        case implementation
    }

    private enum CodingKeys: String, CodingKey {
        case primaryKey, uriRepresentation, isTemporary, storeIdentifier, entityName
    }

    public init(from decoder: any Decoder) throws {
        let outer = try decoder.container(keyedBy: OuterKeys.self)
        let values = try outer.nestedContainer(keyedBy: CodingKeys.self, forKey: .implementation)
        id = ID(
            store: try values.decodeIfPresent(String.self, forKey: .storeIdentifier),
            entity: try values.decode(String.self, forKey: .entityName),
            key: try values.decode(String.self, forKey: .primaryKey),
            isTemporary: try values.decode(Bool.self, forKey: .isTemporary))
    }

    public func encode(to encoder: any Encoder) throws {
        var outer = encoder.container(keyedBy: OuterKeys.self)
        var values = outer.nestedContainer(keyedBy: CodingKeys.self, forKey: .implementation)
        try values.encode(id.key, forKey: .primaryKey)
        try values.encode(id.address, forKey: .uriRepresentation)
        try values.encode(id.isTemporary, forKey: .isTemporary)
        try values.encodeIfPresent(id.store, forKey: .storeIdentifier)
        try values.encode(id.entity, forKey: .entityName)
    }

    public static func == (lhs: PersistentIdentifier, rhs: PersistentIdentifier) -> Bool {
        lhs.id == rhs.id
    }

    public static func < (lhs: PersistentIdentifier, rhs: PersistentIdentifier) -> Bool {
        if lhs.id.store != rhs.id.store { return (lhs.id.store ?? "") < (rhs.id.store ?? "") }
        if lhs.id.entity != rhs.id.entity { return lhs.id.entity < rhs.id.entity }
        // Keys are a letter and a number: `p9` comes before `p10`.
        if lhs.id.key.count != rhs.id.key.count { return lhs.id.key.count < rhs.id.key.count }
        return lhs.id.key < rhs.id.key
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(id)
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }

    public static func identifier<T>(for storeIdentifier: String, entityName: String, primaryKey: T) throws
        -> PersistentIdentifier
    where T: Comparable, T: CustomStringConvertible, T: Decodable, T: Encodable, T: Hashable {
        PersistentIdentifier(
            store: storeIdentifier, entity: entityName, key: primaryKey.description, isTemporary: false)
    }

    static func temporary(entity: String) -> PersistentIdentifier {
        PersistentIdentifier(store: nil, entity: entity, key: UUID().uuidString, isTemporary: true)
    }

    /// The name Core Data has given a saved object.
    static func saved(_ object: NSManagedObjectID) -> PersistentIdentifier {
        let address = object.uriRepresentation()
        return PersistentIdentifier(
            store: address.host, entity: object.entity.name ?? "", key: address.lastPathComponent,
            isTemporary: object.isTemporaryID)
    }
}
