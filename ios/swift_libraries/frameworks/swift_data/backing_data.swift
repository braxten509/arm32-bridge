// Where a model's values are: the protocol apps see and the one kind of it this library makes.
//
// Used by persistent_model.swift, the snapshots and the context.
// Uses model_storage.swift, which holds the values.
//
// Main parts, in order: the protocol, moving between a class and its parents, and this library's backing data.

import Foundation

public protocol BackingData<Model> {
    associatedtype Model: PersistentModel
    init(for modelType: Model.Type)
    var persistentModelID: PersistentIdentifier? { get set }
    var metadata: Any { get }
    @_disfavoredOverload func getValue<Value>(forKey: KeyPath<Model, Value>) -> Value where Value: Decodable
    func getValue<Value>(forKey: KeyPath<Model, Value>) -> Value where Value: PersistentModel
    func getValue<Value>(forKey: KeyPath<Model, Value?>) -> Value? where Value: PersistentModel
    func getValue<Value, OtherModel>(forKey: KeyPath<Model, Value>) -> Value
    where Value: RelationshipCollection, OtherModel == Value.PersistentElement
    func getValue<Value, OtherModel>(forKey: KeyPath<Model, Value>) -> Value
    where Value: Decodable, Value: RelationshipCollection, OtherModel == Value.PersistentElement
    func getTransformableValue<Value>(forKey: KeyPath<Model, Value>) -> Value
    @_disfavoredOverload func setValue<Value>(forKey: KeyPath<Model, Value>, to newValue: Value) where Value: Encodable
    func setValue<Value>(forKey: KeyPath<Model, Value>, to newValue: Value) where Value: PersistentModel
    func setValue<Value>(forKey: KeyPath<Model, Value?>, to newValue: Value?) where Value: PersistentModel
    func setValue<Value, OtherModel>(forKey: KeyPath<Model, Value>, to newValue: Value)
    where Value: RelationshipCollection, OtherModel == Value.PersistentElement
    func setValue<Value, OtherModel>(forKey: KeyPath<Model, Value>, to newValue: Value)
    where Value: Encodable, Value: RelationshipCollection, OtherModel == Value.PersistentElement
    func setTransformableValue<Value>(forKey: KeyPath<Model, Value>, to newValue: Value)
}

/// Backing data of this library, whatever class it is for.
protocol ModelBacking {
    var storage: ModelStorage { get }
}

extension BackingData {
    public func _generateCurrentClassBackingData<CurrentClass>() -> any BackingData<CurrentClass>
    where CurrentClass: PersistentModel {
        if let own = self as Any as? any ModelBacking { return ModelBackingData<CurrentClass>(storage: own.storage) }
        return ModelBackingData<CurrentClass>(for: CurrentClass.self)
    }

    public func _superClassBackingData<SuperClass>(of givenType: any PersistentModel.Type)
        -> any BackingData<SuperClass> where SuperClass: PersistentModel {
        if let own = self as Any as? any ModelBacking { return ModelBackingData<SuperClass>(storage: own.storage) }
        return ModelBackingData<SuperClass>(for: SuperClass.self)
    }
}

final class ModelBackingData<Model: PersistentModel>: BackingData, ModelBacking, @unchecked Sendable {
    let storage: ModelStorage

    init(for modelType: Model.Type) {
        storage = ModelStorage(declared: modelType)
    }

    init(storage: ModelStorage) {
        self.storage = storage
    }

    var persistentModelID: PersistentIdentifier? {
        get { storage.identifier }
        set { storage.identifier = newValue }
    }

    var metadata: Any { storage.shape.properties.map(\.name) }

    @_disfavoredOverload func getValue<Value>(forKey: KeyPath<Model, Value>) -> Value where Value: Decodable {
        storage.value(at: forKey, as: Value.self)
    }

    func getValue<Value>(forKey: KeyPath<Model, Value>) -> Value where Value: PersistentModel {
        storage.value(at: forKey, as: Value.self)
    }

    func getValue<Value>(forKey: KeyPath<Model, Value?>) -> Value? where Value: PersistentModel {
        storage.value(at: forKey, as: Value?.self)
    }

    func getValue<Value, OtherModel>(forKey: KeyPath<Model, Value>) -> Value
    where Value: RelationshipCollection, OtherModel == Value.PersistentElement {
        storage.value(at: forKey, as: Value.self)
    }

    func getValue<Value, OtherModel>(forKey: KeyPath<Model, Value>) -> Value
    where Value: Decodable, Value: RelationshipCollection, OtherModel == Value.PersistentElement {
        storage.value(at: forKey, as: Value.self)
    }

    func getTransformableValue<Value>(forKey: KeyPath<Model, Value>) -> Value {
        storage.value(at: forKey, as: Value.self)
    }

    @_disfavoredOverload func setValue<Value>(forKey: KeyPath<Model, Value>, to newValue: Value)
    where Value: Encodable {
        storage.set(newValue, at: forKey)
    }

    func setValue<Value>(forKey: KeyPath<Model, Value>, to newValue: Value) where Value: PersistentModel {
        storage.set(newValue, at: forKey)
    }

    func setValue<Value>(forKey: KeyPath<Model, Value?>, to newValue: Value?) where Value: PersistentModel {
        storage.set(newValue as Any, at: forKey)
    }

    func setValue<Value, OtherModel>(forKey: KeyPath<Model, Value>, to newValue: Value)
    where Value: RelationshipCollection, OtherModel == Value.PersistentElement {
        storage.set(newValue, at: forKey)
    }

    func setValue<Value, OtherModel>(forKey: KeyPath<Model, Value>, to newValue: Value)
    where Value: Encodable, Value: RelationshipCollection, OtherModel == Value.PersistentElement {
        storage.set(newValue, at: forKey)
    }

    func setTransformableValue<Value>(forKey: KeyPath<Model, Value>, to newValue: Value) {
        storage.set(newValue, at: forKey)
    }
}
