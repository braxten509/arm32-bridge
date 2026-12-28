// Makes the entities of a schema from model classes, following their relationships and their parents.
//
// Used by schema.swift.
// Uses model_shapes.swift and the property classes of the schema.
//
// Main parts, in order: all classes that can be reached, then an entity for each with its properties.

import Foundation

enum SchemaBuilder {
    static func reachable(from types: [any PersistentModel.Type]) -> [any PersistentModel.Type] {
        var seen: Set<ObjectIdentifier> = []
        var found: [any PersistentModel.Type] = []
        var waiting = types
        var place = 0
        while place < waiting.count {
            let type = waiting[place]
            place += 1
            if !seen.insert(ObjectIdentifier(type)).inserted { continue }
            found.append(type)
            let shape = ModelShape.of(type)
            if let parent = shape.parent { waiting.append(parent.type) }
            for property in shape.properties {
                switch property.kind {
                case .toOne(let model), .toMany(let model): waiting.append(model)
                default: break
                }
            }
        }
        return found
    }

    static func entities(for types: [any PersistentModel.Type]) -> [Schema.Entity] {
        let shapes = types.map { ModelShape.of($0) }
        let entities = shapes.map { Schema.Entity($0.name) }
        var byShape: [ObjectIdentifier: Schema.Entity] = [:]
        for (shape, entity) in zip(shapes, entities) { byShape[ObjectIdentifier(shape)] = entity }
        for (shape, entity) in zip(shapes, entities) {
            entity.storedProperties = shape.ownProperties.map { made($0, of: shape) }
            var passedDown: [any SchemaProperty] = []
            var above = shape.parent
            while let parent = above {
                passedDown.insert(contentsOf: parent.ownProperties.map { made($0, of: parent) }, at: 0)
                above = parent.parent
            }
            entity.inheritedProperties = passedDown
            for group in shape.uniqueGroups where !entity.uniquenessConstraints.contains(group) {
                entity.uniquenessConstraints.append(group)
            }
            entity.indices = zip(shape.indexKinds, shape.indexGroups).map { [$0] + $1 }
            if let parent = shape.parent, let above = byShape[ObjectIdentifier(parent)] {
                entity.superentity = above
                above.subentities.insert(entity)
            }
        }
        return entities
    }

    private static func made(_ property: ModelProperty, of shape: ModelShape) -> any SchemaProperty {
        switch property.kind {
        case .toOne(let target), .toMany(let target):
            return relationship(property, of: shape, to: target)
        case .composite(let fields):
            return composite(property, fields.map { element($0, inCase: false) })
        case .raw:
            let rawType = rawValueType(property.type) ?? String.self
            let part = Schema.Attribute(name: property.name, valueType: rawType)
            part.isOptional = true
            return composite(property, [part])
        default:
            return Schema.Attribute(
                name: property.name, originalName: property.attribute?.originalName,
                options: property.attribute?.options ?? [], valueType: property.declaredType,
                defaultValue: property.defaultValue, hashModifier: property.attribute?.hashModifier)
        }
    }

    private static func composite(_ property: ModelProperty, _ parts: [Schema.Attribute]) -> Schema.CompositeAttribute {
        let made = Schema.CompositeAttribute(
            name: property.name, originalName: property.attribute?.originalName,
            options: property.attribute?.options ?? [], valueType: property.declaredType,
            defaultValue: property.defaultValue, hashModifier: property.attribute?.hashModifier)
        made.properties = parts
        return made
    }

    private static func rawValueType(_ type: Any.Type) -> Any.Type? {
        guard let represented = type as? any RawRepresentable.Type else { return nil }
        func raw<Represented: RawRepresentable>(_: Represented.Type) -> Any.Type { Represented.RawValue.self }
        return raw(represented)
    }

    /// A case and what it holds may always be missing, and keeps its type without `Optional` (asked Apple's).
    private static func element(_ field: CompositeField, inCase: Bool) -> Schema.Attribute {
        let declared = field.isOptional && !field.isCase ? optional(field.type) : field.type
        let made: Schema.Attribute
        if case .composite(let inner) = field.kind {
            let composite = Schema.CompositeAttribute(name: field.name, valueType: declared)
            composite.properties = inner.map { element($0, inCase: field.isCase) }
            made = composite
        } else {
            made = Schema.Attribute(name: field.name, valueType: declared)
        }
        if field.isCase || inCase { made.isOptional = true }
        return made
    }

    private static func optional(_ type: Any.Type) -> Any.Type {
        func wrap<Wrapped>(_: Wrapped.Type) -> Any.Type { Wrapped?.self }
        return _openExistential(type, do: wrap)
    }

    private static func relationship(
        _ property: ModelProperty, of shape: ModelShape, to target: any PersistentModel.Type
    ) -> Schema.Relationship {
        // Without `@Relationship` the old name is the name itself and no counts are said (asked Apple's).
        let said = property.relationship
        let made = Schema.Relationship(
            deleteRule: said?.deleteRule ?? .nullify, minimumModelCount: said?.minimumModelCount,
            maximumModelCount: said?.maximumModelCount,
            originalName: said == nil ? property.name : said?.originalName,
            inverse: said?.inverseKeyPath, hashModifier: said?.hashModifier)
        made.options = said?.options ?? []
        made.name = property.name
        made.keypath = property.keyPath
        made.valueType = property.declaredType
        made.destination = ModelShape.of(target).name
        if let back = shape.inverse(of: property) {
            made.inverseName = back.name
            made.inverseKeyPath = back.keyPath
        }
        return made
    }
}
