// Gives a model's own properties bindings.
//
// Used by views that edit observable models.
// Uses Observation and the model bindings in properties.swift.
//
// Main parts, in order: the wrapper, its initializers, and its identity.

import Combine
import Observation

@dynamicMemberLookup
@propertyWrapper
public struct Bindable<Value> {
    public var wrappedValue: Value
    public var projectedValue: Self { return self }

    private init(model: Value) { wrappedValue = model }
}

extension Bindable where Value: AnyObject {
    public subscript<Subject>(
        dynamicMember keyPath: ReferenceWritableKeyPath<Value, Subject>
    ) -> Binding<Subject> { return binding(wrappedValue, keyPath) }
}

extension Bindable where Value: ObservableObject {
    public init(wrappedValue: Value) { self.init(model: wrappedValue) }
}

extension Bindable where Value: AnyObject & Observable {
    public init(wrappedValue: Value) { self.init(model: wrappedValue) }
    public init(_ wrappedValue: Value) { self.init(model: wrappedValue) }
    public init(projectedValue: Self) { self = projectedValue }
}

extension Bindable: Identifiable where Value: Identifiable {
    public var id: Value.ID { return wrappedValue.id }
}

extension Bindable: Sendable where Value: Sendable {}
