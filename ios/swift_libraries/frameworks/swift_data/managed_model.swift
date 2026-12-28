// Turns a schema into the Core Data model that lays out the store's tables.
//
// Used by the model container, the migration and the `_SwiftData_CoreData` layer.
// Uses Core Data's description classes and model_shapes.swift.
//
// Main parts, in order: the model, its entities, attributes and relationships, and merging with another model.

import Foundation
import CoreData

enum ManagedModelBuilder {
    static func model(for schema: Schema) -> NSManagedObjectModel {
        var descriptions: [String: NSEntityDescription] = [:]
        var ordered: [NSEntityDescription] = []
        for entity in schema.entities {
            let description = NSEntityDescription()
            description.name = entity.name
            description.managedObjectClassName = "NSManagedObject"
            descriptions[entity.name] = description
            ordered.append(description)
        }
        let shapes = Dictionary(
            schema.modelTypes.map { (ModelShape.of($0).name, ModelShape.of($0)) },
            uniquingKeysWith: { first, _ in first })

        var links: [(NSRelationshipDescription, Schema.Relationship, String)] = []
        var properties: [String: [NSPropertyDescription]] = [:]
        for entity in schema.entities {
            var list: [NSPropertyDescription] = []
            for property in entity.storedProperties {
                if let relationship = property as? Schema.Relationship {
                    let description = link(relationship, to: descriptions[relationship.destination])
                    links.append((description, relationship, entity.name))
                    list.append(description)
                } else if let attribute = property as? Schema.Attribute {
                    let known = shapes[entity.name]?.property(named: attribute.name)
                    list.append(contentsOf: self.attributes(attribute, known: known))
                }
            }
            properties[entity.name] = list
        }
        for entity in schema.entities {
            descriptions[entity.name]?.properties = properties[entity.name] ?? []
        }
        for entity in schema.entities where !entity.subentities.isEmpty {
            descriptions[entity.name]?.subentities = entity.subentities.map(\.name).sorted()
                .compactMap { descriptions[$0] }
        }
        for (description, relationship, _) in links {
            guard let name = relationship.inverseName, let target = description.destinationEntity,
                  let back = target.relationshipsByName[name]
            else { continue }
            description.inverseRelationship = back
        }
        for entity in schema.entities {
            guard let description = descriptions[entity.name] else { continue }
            if !entity.uniquenessConstraints.isEmpty {
                description.uniquenessConstraints = entity.uniquenessConstraints
            }
            description.indexes = entity.indices.compactMap { index(of: description, over: Array($0.dropFirst())) }
        }
        let model = NSManagedObjectModel()
        model.entities = ordered
        model.versionIdentifiers = [schema.version.description]
        return model
    }

    static func merged(_ schema: Schema, with other: Any) -> NSManagedObjectModel? {
        let made = model(for: schema)
        guard let other = other as? NSManagedObjectModel else { return made }
        return NSManagedObjectModel(byMerging: [made, other])
    }

    private static func index(of entity: NSEntityDescription, over names: [String]) -> NSFetchIndexDescription? {
        let elements = names.compactMap { name in
            entity.propertiesByName[name].map { NSFetchIndexElementDescription(property: $0, collationType: .binary) }
        }
        if elements.isEmpty { return nil }
        // The first word is the kind of index; the name is Apple's.
        let title = "SwiftDataIndexOnBinary" + names.joined()
        return NSFetchIndexDescription(name: title, elements: elements)
    }

    private static func link(
        _ relationship: Schema.Relationship, to target: NSEntityDescription?
    ) -> NSRelationshipDescription {
        let description = NSRelationshipDescription()
        description.name = relationship.name
        description.destinationEntity = target
        description.isOrdered = false
        if relationship.isToOneRelationship {
            description.maxCount = 1
            description.minCount = relationship.isOptional ? 0 : 1
            // A required one may still be empty until the save, which checks it.
            description.isOptional = relationship.isOptional
        } else {
            description.maxCount = relationship.maximumModelCount ?? 0
            description.minCount = relationship.minimumModelCount ?? 0
            description.isOptional = relationship.isOptional
        }
        switch relationship.deleteRule {
        case .noAction: description.deleteRule = .noActionDeleteRule
        case .nullify: description.deleteRule = .nullifyDeleteRule
        case .cascade: description.deleteRule = .cascadeDeleteRule
        case .deny: description.deleteRule = .denyDeleteRule
        }
        if relationship.originalName != relationship.name, !relationship.originalName.isEmpty {
            description.renamingIdentifier = relationship.originalName
        }
        description.versionHashModifier = relationship.hashModifier
        return description
    }

    private static func attributes(_ attribute: Schema.Attribute, known: ModelProperty?) -> [NSAttributeDescription] {
        if let known, !known.columns.isEmpty {
            return known.columns.map { column in
                let made = NSAttributeDescription()
                made.name = column.attribute
                made.attributeType = type(of: column.kind)
                // An enum's one part may always be empty (asked Apple's).
                made.isOptional = column.path.isEmpty || column.isOptional
                made.isTransient = attribute.isEphemeral
                apply(attribute.options, to: made)
                if let value = attribute.defaultValue {
                    let part = ValueConversion.parts(of: value, at: column.path)
                    made.defaultValue = ValueConversion.stored(part, column.kind)
                }
                return made
            }
        }
        let description = NSAttributeDescription()
        description.name = attribute.name
        let unwrapped = ValueKind.unwrap(attribute.valueType).type
        var kind = ValueKind.of(unwrapped)
        if let transformer = attribute.transformerName { kind = .transformed(transformer) }
        description.attributeType = type(of: kind)
        if case .transformed(let transformer) = kind, !transformer.isEmpty {
            description.valueTransformerName = transformer
        }
        description.isOptional = attribute.isOptional
        description.isTransient = attribute.isEphemeral
        if let value = attribute.defaultValue {
            description.defaultValue = start(value, kind)
        }
        // A list of plain values: what Apple's model says of it.
        if case .transformed(let transformer) = kind, transformer.isEmpty {
            description.attributeValueClassName = String(describing: unwrapped)
            description.valueTransformerName = "NSSecureUnarchiveFromData"
        }
        if attribute.originalName != attribute.name, !attribute.originalName.isEmpty {
            description.renamingIdentifier = attribute.originalName
        }
        description.versionHashModifier = attribute.hashModifier
        apply(attribute.options, to: description)
        return [description]
    }

    private static func apply(_ options: [Schema.Attribute.Option], to description: NSAttributeDescription) {
        for option in options {
            switch option.choice {
            case .externalStorage: description.allowsExternalBinaryDataStorage = true
            case .preserveValueOnDeletion: description.preservesValueInHistoryOnDeletion = true
            case .allowsCloudEncryption: description.allowsCloudEncryption = true
            case .spotlight: description.isIndexedBySpotlight = true
            default: break
            }
        }
    }

    /// A default as the store holds it. The macro hands a literal over untyped: `[]` and `[:]` are not of the
    /// property's type.
    private static func start(_ value: Any, _ kind: ValueKind) -> Any? {
        switch kind {
        case .bytes:
            return ValueConversion.stored(value, kind)
        case .coded:
            return ValueConversion.stored(value, kind) ?? literalBytes(value)
        case .transformed(let transformer):
            return transformer.isEmpty ? ValueConversion.flattened(value) as? NSArray : nil
        default:
            return kind.isComparable ? ValueConversion.stored(value, kind) : nil
        }
    }

    private static func literalBytes(_ value: Any) -> NSData? {
        var object = value
        if let pairs = value as? [AnyHashable: Any] {
            object = Dictionary(pairs.map { ("\($0.key.base)", $0.value) }, uniquingKeysWith: { first, _ in first })
        }
        guard JSONSerialization.isValidJSONObject(object) else { return nil }
        return (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])).map { $0 as NSData }
    }

    private static func type(of kind: ValueKind) -> NSAttributeType {
        switch kind {
        case .flag: return .booleanAttributeType
        case .whole(let bits):
            if bits == 16 { return .integer16AttributeType }
            return bits == 32 ? .integer32AttributeType : .integer64AttributeType
        case .real(let single): return single ? .floatAttributeType : .doubleAttributeType
        case .decimal: return .decimalAttributeType
        case .text, .bare: return .stringAttributeType
        case .date: return .dateAttributeType
        case .bytes, .coded, .composite, .toOne, .toMany: return .binaryDataAttributeType
        case .uuid: return .UUIDAttributeType
        case .address: return .URIAttributeType
        case .raw(let inner): return type(of: inner)
        case .transformed: return .transformableAttributeType
        }
    }
}
