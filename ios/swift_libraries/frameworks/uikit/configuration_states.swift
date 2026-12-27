// The current traits, flags and custom values for a view or cell.
//
// Used by UIKit configuration update handlers and content configurations.
// Uses Objective-C state objects when UIKit passes state between views and Swift.
//
// Main parts, in order: the shared state protocol, state values, and their bridges.

import Foundation
import ObjectiveC

public protocol UIConfigurationState {
    init(traitCollection: UITraitCollection)
    var traitCollection: UITraitCollection { get set }
    subscript(key: UIConfigurationStateCustomKey) -> AnyHashable? { get set }
}

private var customConfigurationValuesKey: UInt8 = 0

private struct CustomConfigurationValues: Hashable {
    var values: [UIConfigurationStateCustomKey: AnyHashable] = [:]
    var source: NSObject?

    subscript(key: UIConfigurationStateCustomKey) -> AnyHashable? {
        get {
            if let value = values[key] { return value }
            return source?.perform(NSSelectorFromString("customStateForKey:"), with: key.rawValue)?
                .takeUnretainedValue() as? AnyHashable
        }
        set {
            if source != nil {
                source = source?.copy() as? NSObject
                source?.perform(NSSelectorFromString("setCustomState:forKey:"), with: newValue, with: key.rawValue)
            }
            values[key] = newValue
        }
    }

    func write(to object: NSObject) {
        for (key, value) in values {
            object.perform(NSSelectorFromString("setCustomState:forKey:"), with: value, with: key.rawValue)
        }
        objc_setAssociatedObject(object, &customConfigurationValuesKey, values, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
    }

    init() {}

    init(_ object: NSObject) {
        values = objc_getAssociatedObject(object, &customConfigurationValuesKey)
            as? [UIConfigurationStateCustomKey: AnyHashable] ?? [:]
        source = object.copy() as? NSObject
    }

    static func == (lhs: Self, rhs: Self) -> Bool { lhs.values == rhs.values }

    func hash(into hasher: inout Hasher) { hasher.combine(values) }
}

public struct UIViewConfigurationState: UIConfigurationState, Hashable {
    public var traitCollection: UITraitCollection
    public var isDisabled: Bool = false
    public var isHighlighted: Bool = false
    public var isSelected: Bool = false
    public var isFocused: Bool = false
    public var isPinned: Bool = false
    private var custom = CustomConfigurationValues()

    public init(traitCollection: UITraitCollection) { self.traitCollection = traitCollection }

    public subscript(key: UIConfigurationStateCustomKey) -> AnyHashable? {
        get { custom[key] }
        set { custom[key] = newValue }
    }
}

extension UIViewConfigurationState: _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __UIViewConfigurationState

    @_semantics("convertToObjectiveC")
    public func _bridgeToObjectiveC() -> _ObjectiveCType {
        let object = _ObjectiveCType(traitCollection: traitCollection)
        object.setValue(isDisabled, forKey: "disabled")
        object.setValue(isHighlighted, forKey: "highlighted")
        object.setValue(isSelected, forKey: "selected")
        object.setValue(isFocused, forKey: "focused")
        object.setValue(isPinned, forKey: "pinned")
        custom.write(to: object)
        return object
    }

    public static func _forceBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) {
        _ = _conditionallyBridgeFromObjectiveC(input, result: &result)
    }

    public static func _conditionallyBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) -> Bool {
        var value = Self(traitCollection: input.traitCollection)
        value.isDisabled = input.value(forKey: "disabled") as? Bool ?? false
        value.isHighlighted = input.value(forKey: "highlighted") as? Bool ?? false
        value.isSelected = input.value(forKey: "selected") as? Bool ?? false
        value.isFocused = input.value(forKey: "focused") as? Bool ?? false
        value.isPinned = input.value(forKey: "pinned") as? Bool ?? false
        value.custom = CustomConfigurationValues(input)
        result = value
        return true
    }

    @_effects(readonly)
    public static func _unconditionallyBridgeFromObjectiveC(_ state: _ObjectiveCType?) -> Self {
        guard let state else { return Self(traitCollection: UITraitCollection()) }
        var result: Self?
        _forceBridgeFromObjectiveC(state, result: &result)
        return result!
    }
}

extension UIViewConfigurationState: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { configurationDescription(customMirror) }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: [
            "traitCollection": traitCollection,
            "isDisabled": isDisabled as Any,
            "isHighlighted": isHighlighted as Any,
            "isSelected": isSelected as Any,
            "isFocused": isFocused as Any,
            "isPinned": isPinned as Any,
            "customState": custom.values,
        ], displayStyle: .struct)
    }
}

public struct UICellConfigurationState: UIConfigurationState, Hashable {
    public enum DragState: Hashable {
        case none, lifting, dragging

        fileprivate init(ordinal: Int) {
            switch ordinal {
            case 1: self = .lifting
            case 2: self = .dragging
            default: self = .none
            }
        }

        fileprivate var ordinal: Int {
            switch self {
            case .none: return 0
            case .lifting: return 1
            case .dragging: return 2
            }
        }
    }

    public enum DropState: Hashable {
        case none, notTargeted, targeted

        fileprivate init(ordinal: Int) {
            switch ordinal {
            case 1: self = .notTargeted
            case 2: self = .targeted
            default: self = .none
            }
        }

        fileprivate var ordinal: Int {
            switch self {
            case .none: return 0
            case .notTargeted: return 1
            case .targeted: return 2
            }
        }
    }

    public var traitCollection: UITraitCollection
    public var isDisabled: Bool = false
    public var isHighlighted: Bool = false
    public var isSelected: Bool = false
    public var isFocused: Bool = false
    public var isPinned: Bool = false
    public var isEditing: Bool = false
    public var isExpanded: Bool = false
    public var isSwiped: Bool = false
    public var isReordering: Bool = false
    public var cellDragState: DragState = .none
    public var cellDropState: DropState = .none
    private var custom = CustomConfigurationValues()

    public init(traitCollection: UITraitCollection) { self.traitCollection = traitCollection }

    public subscript(key: UIConfigurationStateCustomKey) -> AnyHashable? {
        get { custom[key] }
        set { custom[key] = newValue }
    }
}

extension UICellConfigurationState: _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __UICellConfigurationState

    @_semantics("convertToObjectiveC")
    public func _bridgeToObjectiveC() -> _ObjectiveCType {
        let object = _ObjectiveCType(traitCollection: traitCollection)
        object.setValue(isDisabled, forKey: "disabled")
        object.setValue(isHighlighted, forKey: "highlighted")
        object.setValue(isSelected, forKey: "selected")
        object.setValue(isFocused, forKey: "focused")
        object.setValue(isPinned, forKey: "pinned")
        object.setValue(isEditing, forKey: "editing")
        object.setValue(isExpanded, forKey: "expanded")
        object.setValue(isSwiped, forKey: "swiped")
        object.setValue(isReordering, forKey: "reordering")
        object.setValue(cellDragState.ordinal, forKey: "cellDragState")
        object.setValue(cellDropState.ordinal, forKey: "cellDropState")
        custom.write(to: object)
        return object
    }

    public static func _forceBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) {
        _ = _conditionallyBridgeFromObjectiveC(input, result: &result)
    }

    public static func _conditionallyBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) -> Bool {
        var value = Self(traitCollection: input.traitCollection)
        value.isDisabled = input.value(forKey: "disabled") as? Bool ?? false
        value.isHighlighted = input.value(forKey: "highlighted") as? Bool ?? false
        value.isSelected = input.value(forKey: "selected") as? Bool ?? false
        value.isFocused = input.value(forKey: "focused") as? Bool ?? false
        value.isPinned = input.value(forKey: "pinned") as? Bool ?? false
        value.isEditing = input.value(forKey: "editing") as? Bool ?? false
        value.isExpanded = input.value(forKey: "expanded") as? Bool ?? false
        value.isSwiped = input.value(forKey: "swiped") as? Bool ?? false
        value.isReordering = input.value(forKey: "reordering") as? Bool ?? false
        value.cellDragState = DragState(ordinal: input.value(forKey: "cellDragState") as? Int ?? 0)
        value.cellDropState = DropState(ordinal: input.value(forKey: "cellDropState") as? Int ?? 0)
        value.custom = CustomConfigurationValues(input)
        result = value
        return true
    }

    @_effects(readonly)
    public static func _unconditionallyBridgeFromObjectiveC(_ state: _ObjectiveCType?) -> Self {
        guard let state else { return Self(traitCollection: UITraitCollection()) }
        var result: Self?
        _forceBridgeFromObjectiveC(state, result: &result)
        return result!
    }
}

extension UICellConfigurationState: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { configurationDescription(customMirror) }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: [
            "traitCollection": traitCollection,
            "isDisabled": isDisabled as Any,
            "isHighlighted": isHighlighted as Any,
            "isSelected": isSelected as Any,
            "isFocused": isFocused as Any,
            "isPinned": isPinned as Any,
            "isEditing": isEditing as Any,
            "isExpanded": isExpanded as Any,
            "isSwiped": isSwiped as Any,
            "isReordering": isReordering as Any,
            "cellDragState": cellDragState as Any,
            "cellDropState": cellDropState as Any,
            "customState": custom.values,
        ], displayStyle: .struct)
    }
}

public struct UIContentUnavailableConfigurationState: UIConfigurationState, Hashable {
    public var traitCollection: UITraitCollection
    public var searchText: String? = nil
    private var custom = CustomConfigurationValues()

    public init(traitCollection: UITraitCollection) { self.traitCollection = traitCollection }

    public subscript(key: UIConfigurationStateCustomKey) -> AnyHashable? {
        get { custom[key] }
        set { custom[key] = newValue }
    }
}

extension UIContentUnavailableConfigurationState: _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __UIContentUnavailableConfigurationState

    @_semantics("convertToObjectiveC")
    public func _bridgeToObjectiveC() -> _ObjectiveCType {
        let object = _ObjectiveCType(traitCollection: traitCollection)
        object.setValue(searchText, forKey: "searchText")
        custom.write(to: object)
        return object
    }

    public static func _forceBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) {
        _ = _conditionallyBridgeFromObjectiveC(input, result: &result)
    }

    public static func _conditionallyBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) -> Bool {
        var value = Self(traitCollection: input.traitCollection)
        value.searchText = input.value(forKey: "searchText") as? String
        value.custom = CustomConfigurationValues(input)
        result = value
        return true
    }

    @_effects(readonly)
    public static func _unconditionallyBridgeFromObjectiveC(_ state: _ObjectiveCType?) -> Self {
        guard let state else { return Self(traitCollection: UITraitCollection()) }
        var result: Self?
        _forceBridgeFromObjectiveC(state, result: &result)
        return result!
    }
}

extension UIContentUnavailableConfigurationState: CustomStringConvertible, CustomDebugStringConvertible,
    CustomReflectable
{
    public var description: String { configurationDescription(customMirror) }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: [
            "traitCollection": traitCollection,
            "searchText": searchText as Any,
            "customState": custom.values,
        ], displayStyle: .struct)
    }
}

func configurationDescription(_ mirror: Mirror) -> String {
    let fields = mirror.children.map { child in "\(child.label ?? ""): \(String(describing: child.value))" }
    return "\(mirror.subjectType)(\(fields.joined(separator: ", ")))"
}

func nativeConfigurationState(_ state: any UIConfigurationState) -> NSObject {
    if let state = state as? UICellConfigurationState { return state._bridgeToObjectiveC() }
    if let state = state as? UIViewConfigurationState { return state._bridgeToObjectiveC() }
    if let state = state as? UIContentUnavailableConfigurationState { return state._bridgeToObjectiveC() }
    return __UIViewConfigurationState(traitCollection: state.traitCollection)
}
