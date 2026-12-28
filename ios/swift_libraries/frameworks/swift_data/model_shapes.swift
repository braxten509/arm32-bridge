// What this library knows of one model class: its stored properties, their key paths and its constraints.
//
// Used by the backing data, the context, the schema builder and predicate_translation.swift.
// Uses the class's own `schemaMetadata` and value_kinds.swift.
//
// Main parts, in order: a property, the shape of a class, finding properties, and the way back of a relationship.

import Foundation
import ObjectiveC

/// One attribute of the table that holds a part of a composite value.
struct CompositeColumn {
    /// The way through the struct's fields; empty for an enum, which is its own single part.
    let path: [String]
    let attribute: String
    let type: Any.Type
    let kind: ValueKind
    let isOptional: Bool
}

struct ModelProperty {
    let name: String
    let originalName: String
    let keyPath: AnyKeyPath
    /// The declared type, with its `Optional`.
    let declaredType: Any.Type
    /// The type without its `Optional`.
    let type: Any.Type
    let isOptional: Bool
    let kind: ValueKind
    let defaultValue: Any?
    let attribute: Schema.Attribute?
    let relationship: Schema.Relationship?
    let columns: [CompositeColumn]

    var isTransient: Bool { attribute?.isEphemeral ?? false }
}

final class ModelShape: @unchecked Sendable {
    private static let lock = NSLock()
    private static var shapes: [ObjectIdentifier: ModelShape] = [:]

    let type: any PersistentModel.Type
    let name: String
    let parent: ModelShape?
    /// Its parents' first.
    let properties: [ModelProperty]
    let ownProperties: [ModelProperty]
    let uniqueGroups: [[String]]
    let indexGroups: [[String]]
    /// "binary" or "rtree" for each of `indexGroups`.
    let indexKinds: [String]
    private let places: [String: Int]
    private let names: [AnyKeyPath: String]

    static func of(_ type: any PersistentModel.Type) -> ModelShape {
        let key = ObjectIdentifier(type)
        lock.lock()
        let known = shapes[key]
        lock.unlock()
        if let known { return known }
        // Made without the lock: the class's own code runs here.
        let made = ModelShape(type)
        lock.lock()
        defer { lock.unlock() }
        if let first = shapes[key] { return first }
        shapes[key] = made
        return made
    }

    private init(_ type: any PersistentModel.Type) {
        self.type = type
        name = String(describing: type)
        let base: AnyClass? = (type as? AnyClass).flatMap { class_getSuperclass($0) }
        let parent = (base as? any PersistentModel.Type).map { ModelShape.of($0) }
        self.parent = parent

        var inherited = parent?.properties ?? []
        var names = parent?.names ?? [:]
        var uniques = parent?.uniqueGroups ?? []
        var indexes = parent?.indexGroups ?? []
        var indexKinds = parent?.indexKinds ?? []
        var taken = Set(inherited.map(\.name))
        for property in inherited { taken.formUnion(property.columns.map(\.attribute)) }

        var fresh: [(Schema.PropertyMetadata, Any.Type)] = []
        var groups: [any PropertyGroups] = []
        for entry in type.schemaMetadata {
            if let group = entry.metadata as? any PropertyGroups {
                groups.append(group)
                continue
            }
            if let known = inherited.firstIndex(where: { $0.name == entry.name }) {
                names[entry.keypath] = inherited[known].name
                continue
            }
            let declared = Swift.type(of: entry.keypath).valueType
            fresh.append((entry, declared))
            names[entry.keypath] = entry.name
        }
        for (entry, declared) in fresh where !ModelShape.hasColumns(entry, declared) {
            taken.insert(entry.name)
        }

        let own = fresh.map { entry, declared -> ModelProperty in
            ModelShape.property(entry, declared, taken: &taken)
        }
        inherited.append(contentsOf: own)
        properties = inherited
        ownProperties = own
        places = Dictionary(inherited.enumerated().map { ($1.name, $0) }, uniquingKeysWith: { first, _ in first })
        self.names = names

        let resolve: ([AnyKeyPath]) -> [String] = { paths in paths.compactMap { names[$0] } }
        for group in groups {
            if group is any UniqueGroups {
                uniques.append(contentsOf: group.groupedKeyPaths.map(resolve).filter { !$0.isEmpty })
            } else if let index = group as? any IndexGroups {
                for (kind, paths) in zip(index.kinds, index.groupedKeyPaths) {
                    let found = resolve(paths)
                    if found.isEmpty { continue }
                    indexes.append(found)
                    indexKinds.append(kind)
                }
            }
        }
        uniqueGroups = uniques
        indexGroups = indexes
        self.indexKinds = indexKinds
    }

    /// Whether a property is stored in parts, which have names of their own.
    private static func hasColumns(_ entry: Schema.PropertyMetadata, _ declared: Any.Type) -> Bool {
        if (entry.metadata as? Schema.Attribute)?.transformerName != nil { return false }
        switch ValueKind.of(ValueKind.unwrap(declared).type) {
        case .composite, .raw: return true
        default: return false
        }
    }

    private static func property(
        _ entry: Schema.PropertyMetadata, _ declared: Any.Type, taken: inout Set<String>
    ) -> ModelProperty {
        let unwrapped = ValueKind.unwrap(declared)
        let attribute = entry.metadata as? Schema.Attribute
        let relationship = entry.metadata as? Schema.Relationship
        var kind = ValueKind.of(unwrapped.type)
        if let transformer = attribute?.transformerName, !kind.isRelationship {
            kind = .transformed(transformer)
        }
        var columns: [CompositeColumn] = []
        if case .composite(let fields) = kind {
            flatten(fields, path: [], optional: unwrapped.isOptional, taken: &taken, into: &columns)
        } else if case .raw(let inner) = kind {
            columns.append(CompositeColumn(
                path: [], attribute: free(entry.name, &taken), type: unwrapped.type, kind: .raw(inner),
                isOptional: unwrapped.isOptional))
        }
        let original = attribute?.originalName ?? relationship?.originalName ?? ""
        return ModelProperty(
            name: entry.name, originalName: original.isEmpty ? entry.name : original, keyPath: entry.keypath,
            declaredType: declared, type: unwrapped.type, isOptional: unwrapped.isOptional, kind: kind,
            defaultValue: entry.defaultValue, attribute: attribute, relationship: relationship, columns: columns)
    }

    /// The attributes a composite value takes, each with a name of its own in the entity.
    private static func flatten(
        _ fields: [CompositeField], path: [String], optional: Bool, taken: inout Set<String>,
        into columns: inout [CompositeColumn]
    ) {
        for field in fields {
            let way = path + [field.name]
            if case .composite(let inner) = field.kind {
                flatten(inner, path: way, optional: optional || field.isOptional, taken: &taken, into: &columns)
                continue
            }
            columns.append(CompositeColumn(
                path: way, attribute: free(field.name, &taken), type: field.type, kind: field.kind,
                isOptional: optional || field.isOptional))
        }
    }

    /// The field's name, with a number when the entity has it already, as Apple's columns are named.
    private static func free(_ name: String, _ taken: inout Set<String>) -> String {
        var attribute = name
        var number = 0
        while taken.contains(attribute) {
            number += 1
            attribute = "\(name)\(number)"
        }
        taken.insert(attribute)
        return attribute
    }

    func property(named name: String) -> ModelProperty? {
        places[name].map { properties[$0] }
    }

    func name(of keyPath: AnyKeyPath) -> String? {
        names[keyPath]
    }

    func keyPath(named name: String) -> AnyKeyPath? {
        property(named: name)?.keyPath
    }

    func property(for keyPath: AnyKeyPath) -> ModelProperty {
        if let name = names[keyPath], let found = property(named: name) { return found }
        fatalError("\(keyPath) is not a stored property of the model \(self.name)")
    }

    /// Whether objects of this shape are objects of the other one too.
    func descends(from other: ModelShape) -> Bool {
        var current: ModelShape? = self
        while let shape = current {
            if shape === other { return true }
            current = shape.parent
        }
        return false
    }

    /// The property on the other side of a relationship: said by either side, or the only one that fits.
    func inverse(of property: ModelProperty) -> ModelProperty? {
        let target: any PersistentModel.Type
        switch property.kind {
        case .toOne(let model), .toMany(let model): target = model
        default: return nil
        }
        let other = ModelShape.of(target)
        if let path = property.relationship?.inverseKeyPath {
            return other.name(of: path).flatMap { other.property(named: $0) }
        }
        let back = other.relationships(to: self)
        if let said = back.first(where: { candidate in
            candidate.relationship?.inverseKeyPath.flatMap { name(of: $0) } == property.name
        }) {
            return said
        }
        if other === self { return nil }
        let free = back.filter { $0.relationship?.inverseKeyPath == nil }
        let mine = relationships(to: other).filter { $0.relationship?.inverseKeyPath == nil }
        if free.count == 1, mine.count == 1, mine[0].name == property.name,
           !mine.isEmpty, !other.isClaimed(free[0], by: self) {
            return free[0]
        }
        return nil
    }

    private func relationships(to other: ModelShape) -> [ModelProperty] {
        properties.filter { property in
            switch property.kind {
            case .toOne(let model), .toMany(let model): return other.descends(from: ModelShape.of(model))
            default: return false
            }
        }
    }

    /// Whether another relationship of `by` already names `property` as its way back.
    private func isClaimed(_ property: ModelProperty, by other: ModelShape) -> Bool {
        other.properties.contains { candidate in
            candidate.relationship?.inverseKeyPath.flatMap { name(of: $0) } == property.name
        }
    }
}
