// The values of one model: its own while it is new, a Core Data object's once a context holds it.
//
// Used by backing_data.swift and the context.
// Uses model_shapes.swift, value_conversion.swift and Observation's registrar inside each model.
//
// Main parts, in order: state and identity, reading, writing, the other side of a new relationship,
// keeping the values of an object that goes away, and telling observers.

import Foundation
import CoreData
import Observation
import ObjectiveC

final class ModelStorage: @unchecked Sendable {
    private let declared: any PersistentModel.Type
    private var adopted: ModelShape?
    weak var model: AnyObject?
    /// Values of a model that is in no context, by property name.
    var values: [String: Any] = [:]
    var object: NSManagedObject?
    weak var context: ModelContext?
    var identifier: PersistentIdentifier?
    var isDeleted = false {
        didSet { for twin in twins { twin.storage.isDeleted = isDeleted } }
    }
    /// Values from before a rollback, which Apple's models still show until they are fetched again.
    var unrefreshed: [String: Any] = [:]
    /// Deleted models a relationship still lists until the next save, by property name.
    var lingering: [String: [any PersistentModel]] = [:]
    /// The order a list was last set in, which the store does not keep.
    var order: [String: [ObjectIdentifier]] = [:]
    /// Every identifier the context knows this model by.
    var knownAs: [PersistentIdentifier] = []
    /// Other models that stand for the same object, after a unique value made two inserts one.
    var twins: [any PersistentModel] = []

    init(declared: any PersistentModel.Type) {
        self.declared = declared
    }

    var shape: ModelShape { adopted ?? ModelShape.of(declared) }

    var persistentModel: (any PersistentModel)? { model as? any PersistentModel }

    /// The model becomes known with its first use; a subclass has more properties than its parent's data says.
    func adopt(_ owner: any PersistentModel) {
        if model === owner { return }
        model = owner
        adopted = ModelShape.of(Swift.type(of: owner))
    }

    func requireIdentifier() -> PersistentIdentifier {
        if let identifier { return identifier }
        let made = PersistentIdentifier.temporary(entity: shape.name)
        identifier = made
        return made
    }

    func value<Value>(at keyPath: AnyKeyPath, as type: Value.Type) -> Value {
        context?.catchUp()
        let property = shape.property(for: keyPath)
        let found: Any?
        if let kept = unrefreshed[property.name] {
            found = kept
        } else if let object {
            found = read(property, from: object)
        } else {
            found = values[property.name] ?? property.defaultValue
        }
        if let found, let same = found as? Value { return same }
        if let list = property.type as? any ModelListType.Type, let empty = list.make([]) as? Value,
           !property.isOptional {
            return empty
        }
        if let optional = Value.self as? any OptionalType.Type, let empty = optional.emptyValue as? Value {
            return empty
        }
        fatalError("\(shape.name).\(property.name) has no value")
    }

    func set(_ value: Any, at keyPath: AnyKeyPath) {
        context?.catchUp()
        let property = shape.property(for: keyPath)
        unrefreshed[property.name] = nil
        if let context, object != nil {
            context.write(value, to: property, of: self)
        } else if let object {
            write(value, to: property, object)
        } else {
            setNew(value, property)
        }
    }

    /// A property of the object that stands for this model, as the property's Swift type.
    func read(_ property: ModelProperty, from object: NSManagedObject) -> Any? {
        switch property.kind {
        case .toOne:
            guard let other = object.value(forKey: property.name) as? NSManagedObject, let context else { return nil }
            return context.model(holding: other)
        case .toMany:
            guard let list = property.type as? any ModelListType.Type else { return nil }
            let others = (object.value(forKey: property.name) as? NSSet)?.allObjects as? [NSManagedObject] ?? []
            let places = Dictionary(
                (order[property.name] ?? []).enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first })
            let sorted = others.enumerated().sorted { first, second in
                let left = places[ObjectIdentifier(first.element)] ?? places.count + first.offset
                let right = places[ObjectIdentifier(second.element)] ?? places.count + second.offset
                return left < right
            }
            var models = sorted.compactMap { context?.model(holding: $0.element) }
            for gone in lingering[property.name] ?? [] where !models.contains(where: { $0 === gone }) {
                models.append(gone)
            }
            return list.make(models)
        default:
            return Self.value(of: property) { object.value(forKey: $0) }
        }
    }

    /// A property that is not a relationship, from whatever holds its attributes by name.
    static func value(of property: ModelProperty, stored: (String) -> Any?) -> Any? {
        if let column = property.columns.first, column.path.isEmpty {
            return ValueConversion.swiftValue(stored(column.attribute), column.kind, column.type)
        }
        if case .composite(let fields) = property.kind {
            var parts: [[String]: Any] = [:]
            for column in property.columns {
                parts[column.path] = stored(column.attribute)
            }
            let none = property.isOptional ? nil : ValueConversion.empty(of: fields)
            guard let record = ValueConversion.tree(fields, at: [], parts) ?? none,
                  let decodable = property.type as? any Decodable.Type
            else { return nil }
            return try? TreeDecoder.value(decodable, from: record)
        }
        return ValueConversion.swiftValue(stored(property.name), property.kind, property.type)
    }

    /// Writes a value that is not a relationship into the object.
    func write(_ value: Any?, to property: ModelProperty, _ object: NSManagedObject) {
        switch property.kind {
        case .toOne, .toMany:
            return
        default:
            if property.columns.isEmpty {
                object.setValue(ValueConversion.stored(value, property.kind), forKey: property.name)
                return
            }
            for column in property.columns {
                let part = ValueConversion.parts(of: value, at: column.path)
                object.setValue(ValueConversion.stored(part, column.kind), forKey: column.attribute)
            }
        }
    }

    /// The models a relationship's value names.
    static func related(_ value: Any?) -> [any PersistentModel] {
        guard let value = ValueConversion.flattened(value) else { return [] }
        if let one = value as? any PersistentModel { return [one] }
        if let list = value as? any ModelListType { return list.listedModels }
        return []
    }

    private func setNew(_ value: Any, _ property: ModelProperty) {
        let before = property.kind.isRelationship ? Self.related(values[property.name]) : []
        values[property.name] = value
        guard property.kind.isRelationship, let owner = persistentModel else { return }
        let after = Self.related(value)
        if let context = after.lazy.compactMap({ $0.storage.context }).first {
            context.insert(model: owner)
            return
        }
        guard let back = shape.inverse(of: property) else { return }
        for other in before where !after.contains(where: { $0 === other }) {
            other.storage.unlink(owner, from: back)
        }
        for other in after where !before.contains(where: { $0 === other }) {
            other.storage.link(owner, to: back, of: other)
        }
    }

    /// The way back of a relationship that was set on a model in no context.
    private func link(_ other: any PersistentModel, to property: ModelProperty, of this: any PersistentModel) {
        if object != nil { return }
        if case .toMany = property.kind, let list = property.type as? any ModelListType.Type {
            var models = Self.related(values[property.name])
            if !models.contains(where: { $0 === other }) { models.append(other) }
            values[property.name] = list.make(models)
        } else {
            // What it was tied to before lets go of it, or both would list it.
            if let before = Self.related(values[property.name]).first, before !== other,
               let forward = shape.inverse(of: property) {
                before.storage.unlink(this, from: forward)
            }
            values[property.name] = other
        }
        announce([property.name])
    }

    private func unlink(_ other: any PersistentModel, from property: ModelProperty) {
        if object != nil { return }
        if case .toMany = property.kind, let list = property.type as? any ModelListType.Type {
            values[property.name] = list.make(Self.related(values[property.name]).filter { $0 !== other })
        } else {
            values[property.name] = nil
        }
        announce([property.name])
    }

    /// The object's values as they are now, to stay readable once the object is gone.
    ///
    /// Without firing faults, an object whose values were never read gives none: its row may be gone.
    func currentValues(firingFaults: Bool = true) -> [String: Any] {
        guard let object, firingFaults || !object.isFault else { return values }
        var kept: [String: Any] = [:]
        for property in shape.properties {
            if let value = read(property, from: object) { kept[property.name] = value }
        }
        // What a rollback left showing goes on showing, through a delete too (asked Apple's).
        for (name, value) in unrefreshed { kept[name] = value }
        return kept
    }

    func keepValues(firingFaults: Bool = true) {
        if object != nil { keep(currentValues(firingFaults: firingFaults)) }
    }

    func keep(_ kept: [String: Any]) {
        values = kept
        unrefreshed = [:]
        lingering = [:]
    }

    /// Leaves the context; the model lives on with the values it had.
    func detach() {
        object = nil
        context = nil
        order = [:]
        for twin in twins {
            twin.storage.keep(values)
            twin.storage.detach()
        }
    }

    /// Tells what watches these properties that they changed without the model's own setter.
    func announce(_ names: [String]) {
        for twin in twins { twin.storage.announce(names) }
        guard let owner = persistentModel, let registrar = Self.registrar(in: owner) else { return }
        for name in names {
            guard let keyPath = shape.keyPath(named: name) else { continue }
            Self.tell(registrar, owner, keyPath)
        }
    }

    func announceAll() {
        announce(shape.properties.map(\.name))
    }

    /// Read through the runtime, as a model may show a mirror of its own that leaves the registrar out.
    private static func registrar(in model: AnyObject) -> ObservationRegistrar? {
        var next: AnyClass? = Swift.type(of: model)
        while let current = next {
            for child in RuntimeValues.children(of: model, inClass: current) {
                if let registrar = child.value as? ObservationRegistrar { return registrar }
            }
            next = class_getSuperclass(current)
        }
        return nil
    }

    private static func tell<Model: PersistentModel>(
        _ registrar: ObservationRegistrar, _ model: Model, _ keyPath: AnyKeyPath
    ) {
        func open<Value>(_ type: Value.Type) {
            guard let typed = keyPath as? KeyPath<Model, Value> else { return }
            registrar.willSet(model, keyPath: typed)
            registrar.didSet(model, keyPath: typed)
        }
        _openExistential(Swift.type(of: keyPath).valueType, do: open)
    }
}
