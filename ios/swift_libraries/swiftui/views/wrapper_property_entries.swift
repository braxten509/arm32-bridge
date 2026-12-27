// The entry points that property wrappers must have under their own names.
//
// Used by programs' compiled code, which names them on the wrapper's own type.
// Uses nothing: the engine connects properties by reading the view's fields, in `properties.swift`.
//
// Main parts, in order: bindings and settings, models, saved state, and the app delegate.

/// The mark, among a property's abilities, of one that may only be updated on the main thread.
private let updatesOnMainThread: UInt32 = 1 << 1

extension Binding {
    nonisolated public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    nonisolated public static var _propertyStorageSize: Int? { return nil }
}

extension Environment {
    nonisolated public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    nonisolated public static var _propertyStorageSize: Int? { return nil }
}

extension EnvironmentObject {
    nonisolated public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    nonisolated public static var _propertyBehaviors: UInt32 { return updatesOnMainThread }
    nonisolated public static var _propertyStorageSize: Int? { return nil }
}

extension LazyState {
    nonisolated public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    nonisolated public static var _propertyStorageSize: Int? { return nil }
}

extension Namespace {
    nonisolated public static var _propertyStorageSize: Int? { return nil }
}

extension ObservedObject {
    nonisolated public static var _propertyStorageSize: Int? { return nil }
}

extension State {
    nonisolated public static var _propertyStorageSize: Int? { return nil }
}

extension StateObject {
    nonisolated public static var _propertyStorageSize: Int? { return nil }
}

extension UIApplicationDelegateAdaptor {
    nonisolated public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    nonisolated public static var _propertyStorageSize: Int? { return nil }
}
