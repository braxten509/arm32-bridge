// The shape of an app's data: the schema, its version and what a model class says about each property.
//
// Used by apps that save their data with SwiftData, and by the model container.
// Uses schema_entity.swift for the entities and schema_building.swift to read model classes.
//
// Main parts, in order: the schema, coding and files, its version, property metadata and Core Data's model.

import Foundation
import CoreData

final public class Schema: Codable, Hashable {
    public static let schemaEncodingVersion = Schema.Version(1, 0, 0)

    final public let encodingVersion: Schema.Version
    final public let version: Schema.Version
    final public let entities: [Schema.Entity]
    final public let entitiesByName: [String: Schema.Entity]
    /// The model classes it was made from; a schema made by hand or read from a file has none.
    final let modelTypes: [any PersistentModel.Type]

    private enum CodingKeys: String, CodingKey {
        case encodingVersion, version, entities
    }

    public init() {
        encodingVersion = Schema.schemaEncodingVersion
        version = Schema.Version(1, 0, 0)
        entities = []
        entitiesByName = [:]
        modelTypes = []
    }

    public init(_ entities: Schema.Entity..., version: Schema.Version = Version(1, 0, 0)) {
        encodingVersion = Schema.schemaEncodingVersion
        self.version = version
        self.entities = entities
        entitiesByName = Dictionary(entities.map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
        modelTypes = []
    }

    public convenience init(_ types: any PersistentModel.Type..., version: Schema.Version = Version(1, 0, 0)) {
        self.init(types, version: version)
    }

    public init(_ types: [any PersistentModel.Type], version: Schema.Version = Version(1, 0, 0)) {
        encodingVersion = Schema.schemaEncodingVersion
        self.version = version
        let reached = SchemaBuilder.reachable(from: types)
        let built = SchemaBuilder.entities(for: reached)
        entities = built
        entitiesByName = Dictionary(built.map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
        modelTypes = reached
    }

    public convenience init(versionedSchema: any VersionedSchema.Type) {
        self.init(versionedSchema.models, version: versionedSchema.versionIdentifier)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        encodingVersion = try values.decode(Schema.Version.self, forKey: .encodingVersion)
        version = try values.decode(Schema.Version.self, forKey: .version)
        let decoded = try values.decode([Schema.Entity].self, forKey: .entities)
        let byName = Dictionary(decoded.map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
        for entity in decoded {
            if let parent = entity.superentityName.flatMap({ byName[$0] }) {
                entity.superentity = parent
                parent.subentities.insert(entity)
            }
        }
        entities = decoded
        entitiesByName = byName
        modelTypes = []
    }

    final public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encode(encodingVersion, forKey: .encodingVersion)
        try values.encode(version, forKey: .version)
        try values.encode(entities, forKey: .entities)
    }

    public static func == (lhs: Schema, rhs: Schema) -> Bool {
        lhs === rhs || (lhs.version == rhs.version && Set(lhs.entities) == Set(rhs.entities))
    }

    final public func hash(into hasher: inout Hasher) {
        hasher.combine(version)
        hasher.combine(Set(entities))
    }

    final public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }

    final public func save(to toURL: URL) throws {
        try JSONEncoder().encode(self).write(to: toURL, options: .atomic)
    }

    public static func load(from fromURL: URL) throws -> Schema {
        try JSONDecoder().decode(Schema.self, from: Data(contentsOf: fromURL))
    }

    final public func entity<T>(for type: T.Type) -> Schema.Entity? where T: PersistentModel {
        entitiesByName[Schema.entityName(for: type)]
    }

    public static func entityName<T>(for type: T.Type) -> String where T: PersistentModel {
        String(describing: type)
    }

    public struct Version: Codable, Comparable, CustomStringConvertible, Hashable {
        public let major: Int
        public let minor: Int
        public let patch: Int

        public init(_ major: Int, _ minor: Int, _ patch: Int) {
            self.major = major
            self.minor = minor
            self.patch = patch
        }

        private enum CodingKeys: String, CodingKey {
            case major, minor, patch
        }

        public init(from decoder: any Decoder) throws {
            let values = try decoder.container(keyedBy: CodingKeys.self)
            major = try values.decode(Int.self, forKey: .major)
            minor = try values.decode(Int.self, forKey: .minor)
            patch = try values.decode(Int.self, forKey: .patch)
        }

        public func encode(to encoder: any Encoder) throws {
            var values = encoder.container(keyedBy: CodingKeys.self)
            try values.encode(major, forKey: .major)
            try values.encode(minor, forKey: .minor)
            try values.encode(patch, forKey: .patch)
        }

        @inlinable public static func == (lhs: Schema.Version, rhs: Schema.Version) -> Bool {
            !(lhs < rhs) && !(lhs > rhs)
        }

        public static func < (lhs: Schema.Version, rhs: Schema.Version) -> Bool {
            (lhs.major, lhs.minor, lhs.patch) < (rhs.major, rhs.minor, rhs.patch)
        }

        public var description: String { "\(major).\(minor).\(patch)" }

        public func hash(into hasher: inout Hasher) {
            hasher.combine(major)
            hasher.combine(minor)
            hasher.combine(patch)
        }

        public var hashValue: Int {
            var hasher = Hasher()
            hash(into: &hasher)
            return hasher.finalize()
        }
    }

    public struct PropertyMetadata {
        let name: String
        let keypath: AnyKeyPath
        let defaultValue: Any?
        let metadata: (any SchemaProperty)?

        public init(
            name: String, keypath: AnyKeyPath, defaultValue: Any? = nil, metadata: (any SchemaProperty)? = nil
        ) {
            self.name = name
            self.keypath = keypath
            self.defaultValue = defaultValue
            self.metadata = metadata
        }
    }
}

extension Schema: CustomDebugStringConvertible {
    final public var debugDescription: String {
        let head = "Schema\nschemaEncodingVersion: \(Schema.schemaEncodingVersion)\n"
            + "encodingVersion: \(encodingVersion)\nentities:\n"
        return head + entities.map(\.debugDescription).joined(separator: "\n")
    }
}

extension Schema: Sendable {}

extension Schema.Version: Sendable {}

// What the Core Data side of SwiftData asks for; `Any` keeps Core Data's types out of these names.
extension Schema {
    public func _coreDataMakeManagedObjectModel() -> Any? {
        ManagedModelBuilder.model(for: self)
    }

    public static func _coreDataMakeManagedObjectModel(_ types: [any PersistentModel.Type]) -> Any? {
        ManagedModelBuilder.model(for: Schema(types))
    }

    public func _coreDataManagedObjectModel(mergedWith model: Any) -> Any? {
        ManagedModelBuilder.merged(self, with: model)
    }

    public static func _coreDataManagedObjectModel(
        for types: [any PersistentModel.Type], mergedWith model: Any
    ) -> Any? {
        ManagedModelBuilder.merged(Schema(types), with: model)
    }
}
