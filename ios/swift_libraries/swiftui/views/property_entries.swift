// The entry points that each property wrapper must have itself.
//
// Used by programs' compiled code, which names them on the wrapper's own type.
// Uses nothing: the engine finds and connects properties by reading the view's fields.
//
// Main parts, in order: focus wrappers, saved values, and fetched values.

extension AccessibilityFocusState {
    public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    public static var _propertyStorageSize: Int? { return nil }
}

extension FocusState {
    public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    public static var _propertyStorageSize: Int? { return nil }
}

extension FocusedBinding {
    public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    public static var _propertyStorageSize: Int? { return nil }
}

extension FocusedValue {
    public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    public static var _propertyStorageSize: Int? { return nil }
}

extension FocusedObject {
    public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    public static var _propertyBehaviors: UInt32 { return 0 }
    public static var _propertyStorageSize: Int? { return nil }
}

extension AppStorage {
    public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    public static var _propertyStorageSize: Int? { return nil }
}

extension SceneStorage {
    public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    public static var _propertyStorageSize: Int? { return nil }
}

extension FetchRequest {
    public static var _propertyBehaviors: UInt32 { return 0 }
}

extension SectionedFetchRequest {
    public static var _propertyBehaviors: UInt32 { return 0 }
}
