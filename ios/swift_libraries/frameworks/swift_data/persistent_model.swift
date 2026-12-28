// What every model class is: the protocol `@Model` makes it follow, and how its properties are read and set.
//
// Used by apps' model classes; their macro-written accessors call these.
// Uses backing_data.swift and model_storage.swift.
//
// Main parts, in order: the protocol, reading, writing, a model's state, and lists of models.

import Foundation
import Observation

public protocol PersistentModel: AnyObject, Observation.Observable, Hashable, Identifiable, SendableMetatype {
    init(backingData: any BackingData<Self>)
    var persistentBackingData: any BackingData<Self> { get set }
    static var schemaMetadata: [Schema.PropertyMetadata] { get }
    associatedtype Root: PersistentModel = Self
}

extension PersistentModel {
    public static func createBackingData<P>() -> some BackingData<P> where P: PersistentModel {
        ModelBackingData<P>(for: P.self)
    }

    /// What this library keeps for the model, which from now on knows the model itself.
    var storage: ModelStorage {
        let data = persistentBackingData
        guard let own = data as Any as? any ModelBacking else {
            fatalError("A model of \(Self.self) has backing data that did not come from its own model class")
        }
        own.storage.adopt(self)
        return own.storage
    }

    private var data: any BackingData<Self> {
        _ = storage
        return persistentBackingData
    }

    @_disfavoredOverload public func getValue<Value>(forKey: KeyPath<Self, Value>) -> Value where Value: Decodable {
        data.getValue(forKey: forKey)
    }

    public func getValue<Value>(forKey: KeyPath<Self, Value>) -> Value where Value: PersistentModel {
        data.getValue(forKey: forKey)
    }

    public func getValue<Value>(forKey: KeyPath<Self, Value?>) -> Value? where Value: PersistentModel {
        data.getValue(forKey: forKey)
    }

    public func getValue<Value, OtherModel>(forKey: KeyPath<Self, Value>) -> Value
    where Value: RelationshipCollection, OtherModel == Value.PersistentElement {
        data.getValue(forKey: forKey)
    }

    public func getValue<Value, OtherModel>(forKey: KeyPath<Self, Value>) -> Value
    where Value: Decodable, Value: RelationshipCollection, OtherModel == Value.PersistentElement {
        data.getValue(forKey: forKey)
    }

    public func getTransformableValue<Value>(forKey: KeyPath<Self, Value>) -> Value {
        data.getTransformableValue(forKey: forKey)
    }

    @_disfavoredOverload public func setValue<Value>(forKey: KeyPath<Self, Value>, to newValue: Value)
    where Value: Encodable {
        data.setValue(forKey: forKey, to: newValue)
    }

    public func setValue<Value>(forKey: KeyPath<Self, Value>, to newValue: Value) where Value: PersistentModel {
        data.setValue(forKey: forKey, to: newValue)
    }

    public func setValue<Value>(forKey: KeyPath<Self, Value?>, to newValue: Value?) where Value: PersistentModel {
        data.setValue(forKey: forKey, to: newValue)
    }

    public func setValue<Value, OtherModel>(forKey: KeyPath<Self, Value>, to newValue: Value)
    where Value: RelationshipCollection, OtherModel == Value.PersistentElement {
        data.setValue(forKey: forKey, to: newValue)
    }

    public func setValue<Value, OtherModel>(forKey: KeyPath<Self, Value>, to newValue: Value)
    where Value: Encodable, Value: RelationshipCollection, OtherModel == Value.PersistentElement {
        data.setValue(forKey: forKey, to: newValue)
    }

    public func setTransformableValue<Value>(forKey: KeyPath<Self, Value>, to newValue: Value) {
        data.setTransformableValue(forKey: forKey, to: newValue)
    }

    public var modelContext: ModelContext? { storage.context }

    public var persistentModelID: PersistentIdentifier { storage.requireIdentifier() }

    /// Two contexts' objects for one row are not equal (asked Apple's): a model is equal to itself only.
    public static func == (lhs: Self, rhs: Self) -> Bool {
        lhs === rhs
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(ObjectIdentifier(self))
    }

    public var id: PersistentIdentifier { persistentModelID }

    public var hasChanges: Bool {
        guard let object = storage.object else { return false }
        return object.isInserted || object.isUpdated || object.isDeleted
    }

    public var isDeleted: Bool { storage.isDeleted }
}

public protocol RelationshipCollection {
    associatedtype PersistentElement: PersistentModel
}

extension Array: RelationshipCollection where Element: PersistentModel {
    public typealias PersistentElement = Element
}

extension Optional: RelationshipCollection where Wrapped: Sequence, Wrapped.Element: PersistentModel {
    public typealias PersistentElement = Wrapped.Element
}
