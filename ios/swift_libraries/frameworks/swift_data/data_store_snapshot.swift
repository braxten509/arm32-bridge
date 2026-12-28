// A model's values as a store of an app's own gets and gives them: by property name, ready to be coded.
//
// Used by custom_stores.swift, default_store.swift and apps' own stores.
// Uses model_storage.swift and value_conversion.swift.
//
// Main parts, in order: the protocol, coding keys, the default snapshot, its coding and applying one.

import Foundation

public typealias DataStoreSnapshotValue = Codable & Sendable

public protocol DataStoreSnapshot: Decodable, Encodable, Sendable {
    var persistentIdentifier: PersistentIdentifier { get }
    init(from: any BackingData, relatedBackingDatas: inout [PersistentIdentifier: any BackingData])
    func copy(
        persistentIdentifier: PersistentIdentifier,
        remappedIdentifiers: [PersistentIdentifier: PersistentIdentifier]?
    ) -> Self
}

public protocol _DataStoreSnapshotValueAccess: DataStoreSnapshot {
    func getValue(for attribute: Schema.Attribute) -> Any?
    func getValue(for relationship: Schema.Relationship) -> Any?
}

extension _DataStoreSnapshotValueAccess {
    public func _applyToBackingData(_ backingData: any BackingData) -> Bool {
        SnapshotApplying.apply(self, to: backingData)
    }
}

extension DataStoreSnapshot {
    public func _applyToBackingData(_ backingData: any BackingData) -> Bool {
        SnapshotApplying.apply(self, to: backingData)
    }
}

extension BackingData {
    public func _updateFromSnapshot(_ snapshot: any DataStoreSnapshot) -> Bool {
        SnapshotApplying.apply(snapshot, to: self)
    }

    public func _updateFromSlottedSnapshot(_ snapshot: any _DataStoreSnapshotValueAccess) -> Bool {
        SnapshotApplying.apply(snapshot, to: self)
    }
}

public enum DataStoreSnapshotCodingKey: CodingKey {
    case persistentIdentifier
    case modeledProperty(String)

    private static let identifierName = "persistentIdentifier"

    public var stringValue: String {
        switch self {
        case .persistentIdentifier: return Self.identifierName
        case .modeledProperty(let name): return name
        }
    }

    public init?(stringValue: String) {
        self = stringValue == Self.identifierName ? .persistentIdentifier : .modeledProperty(stringValue)
    }

    public var intValue: Int? { nil }

    public init?(intValue: Int) {
        return nil
    }
}

public struct DefaultSnapshot: _DataStoreSnapshotValueAccess {
    public let persistentIdentifier: PersistentIdentifier
    /// By property name: a Swift value, an identifier or a list of them, or what a decoder read.
    var values: [String: Any]

    public init(from backingData: any BackingData, relatedBackingDatas: inout [PersistentIdentifier: any BackingData]) {
        guard let own = backingData as Any as? any ModelBacking else {
            persistentIdentifier = backingData.persistentModelID ?? PersistentIdentifier.temporary(entity: "")
            values = [:]
            return
        }
        let storage = own.storage
        persistentIdentifier = storage.requireIdentifier()
        var found: [String: Any] = [:]
        for property in storage.shape.properties where !property.isTransient {
            let value: Any?
            if let object = storage.object {
                value = storage.read(property, from: object)
            } else {
                value = storage.values[property.name] ?? property.defaultValue
            }
            if property.kind.isRelationship {
                let targets = ModelStorage.related(value)
                for target in targets {
                    relatedBackingDatas[target.persistentModelID] = DefaultSnapshot.backing(of: target)
                }
                if case .toMany = property.kind {
                    found[property.name] = targets.map(\.persistentModelID)
                } else if let target = targets.first {
                    found[property.name] = target.persistentModelID
                }
            } else if let value = ValueConversion.flattened(value) {
                found[property.name] = value
            }
        }
        values = found
    }

    init(identifier: PersistentIdentifier, values: [String: Any]) {
        persistentIdentifier = identifier
        self.values = values
    }

    static func backing<Model: PersistentModel>(of model: Model) -> any BackingData {
        model.persistentBackingData
    }

    public func getValue(for attribute: Schema.Attribute) -> Any? { values[attribute.name] }

    public func getValue(for relationship: Schema.Relationship) -> Any? { values[relationship.name] }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: DataStoreSnapshotCodingKey.self)
        persistentIdentifier = try container.decode(PersistentIdentifier.self, forKey: .persistentIdentifier)
        var found: [String: Any] = [:]
        for key in container.allKeys {
            guard case .modeledProperty(let name) = key else { continue }
            if let value = try container.decode(SnapshotValue.self, forKey: key).plain { found[name] = value }
        }
        values = found
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: DataStoreSnapshotCodingKey.self)
        try container.encode(persistentIdentifier, forKey: .persistentIdentifier)
        for (name, value) in values.sorted(by: { $0.key < $1.key }) {
            let key = DataStoreSnapshotCodingKey.modeledProperty(name)
            if let encodable = value as? any Encodable {
                try encodable.encode(to: container.superEncoder(forKey: key))
            } else {
                try container.encode(SnapshotValue(value), forKey: key)
            }
        }
    }

    public func copy(
        persistentIdentifier: PersistentIdentifier,
        remappedIdentifiers: [PersistentIdentifier: PersistentIdentifier]? = [:]
    ) -> DefaultSnapshot {
        let map = remappedIdentifiers ?? [:]
        let changed = values.mapValues { value -> Any in
            if let identifier = value as? PersistentIdentifier { return map[identifier] ?? identifier }
            if let list = value as? [PersistentIdentifier] { return list.map { map[$0] ?? $0 } }
            return value
        }
        return DefaultSnapshot(identifier: persistentIdentifier, values: changed)
    }
}

/// Any value a coder can carry, for snapshots read without knowing their schema.
struct SnapshotValue: Codable {
    let plain: Any?

    init(_ plain: Any?) {
        self.plain = plain
    }

    private struct Name: CodingKey {
        let stringValue: String
        var intValue: Int? { nil }

        init(stringValue: String) {
            self.stringValue = stringValue
        }

        init?(intValue: Int) {
            return nil
        }
    }

    init(from decoder: any Decoder) throws {
        if let map = try? decoder.container(keyedBy: Name.self) {
            // An identifier codes itself as one object with this single key.
            if map.allKeys.map(\.stringValue) == ["implementation"],
               let identifier = try? PersistentIdentifier(from: decoder) {
                plain = identifier
                return
            }
            var values: [String: Any] = [:]
            for key in map.allKeys {
                if let value = try map.decode(SnapshotValue.self, forKey: key).plain { values[key.stringValue] = value }
            }
            plain = values
            return
        }
        if var list = try? decoder.unkeyedContainer() {
            var values: [Any] = []
            while !list.isAtEnd { values.append(try list.decode(SnapshotValue.self).plain ?? NSNull()) }
            if !values.isEmpty, let identifiers = values as? [PersistentIdentifier] {
                plain = identifiers
            } else {
                plain = values
            }
            return
        }
        let single = try decoder.singleValueContainer()
        if single.decodeNil() {
            plain = nil
        } else if let flag = try? single.decode(Bool.self) {
            plain = flag
        } else if let number = try? single.decode(Int64.self) {
            plain = NSNumber(value: number)
        } else if let number = try? single.decode(Double.self) {
            plain = NSNumber(value: number)
        } else {
            plain = try single.decode(String.self)
        }
    }

    func encode(to encoder: any Encoder) throws {
        if let map = plain as? [String: Any] {
            var container = encoder.container(keyedBy: Name.self)
            for (name, value) in map { try container.encode(SnapshotValue(value), forKey: Name(stringValue: name)) }
        } else if let list = plain as? [Any] {
            var container = encoder.unkeyedContainer()
            for value in list { try container.encode(SnapshotValue(value)) }
        } else if let encodable = plain as? any Encodable {
            try encodable.encode(to: encoder)
        } else {
            var container = encoder.singleValueContainer()
            try container.encodeNil()
        }
    }
}

enum SnapshotApplying {
    /// Any snapshot as the default kind, by coding it when it is an app's own.
    static func standard(_ snapshot: any DataStoreSnapshot) -> DefaultSnapshot? {
        if let same = snapshot as? DefaultSnapshot { return same }
        guard let data = try? JSONEncoder().encode(snapshot) else { return nil }
        return try? JSONDecoder().decode(DefaultSnapshot.self, from: data)
    }

    static func apply(_ snapshot: any DataStoreSnapshot, to backingData: any BackingData) -> Bool {
        guard let own = backingData as Any as? any ModelBacking, let found = standard(snapshot) else { return false }
        let storage = own.storage
        storage.identifier = found.persistentIdentifier
        for property in storage.shape.properties where !property.kind.isRelationship && !property.isTransient {
            guard let keyPath = storage.shape.keyPath(named: property.name) else { continue }
            if let raw = found.values[property.name] {
                if let value = ValueConversion.swiftValue(raw, property.kind, property.type) {
                    storage.set(value, at: keyPath)
                }
            } else if property.isOptional {
                // What a snapshot leaves out is empty, and not the default the store's model starts with.
                storage.set(Optional<Any>.none as Any, at: keyPath)
            }
        }
        return true
    }
}
