// The calls each kept property offers to programs that connect properties themselves.
//
// Used by compiled programs that name a wrapper's own entry point.
// Uses nothing further: views connect their properties from their list of fields, in `properties.swift`.
//
// Main parts, in order: state, models, and namespaces.

/// The mark, among a property's abilities, of one that may only be updated on the main thread.
private let updatesOnMainThread: UInt32 = 1 << 1

extension State {
    public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
}

extension ObservedObject {
    nonisolated public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    nonisolated public static var _propertyBehaviors: UInt32 { return updatesOnMainThread }
}

extension StateObject {
    nonisolated public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    nonisolated public static var _propertyBehaviors: UInt32 { return updatesOnMainThread }
}

extension Namespace {
    public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
}
