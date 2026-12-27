// Parts of focus, the digital crown and dragging that a phone accepts and does nothing with.
//
// Used by programs shared with a television, a watch or a Mac.
// Uses plain view modifiers that leave their view as it is.
//
// Main parts, in order: the focus system, default focus, idle modifiers, and debug choices.

public struct _FocusSystem {
    public func resetToDefault() {}
}

extension EnvironmentValues {
    public var _focusSystem: _FocusSystem { return _FocusSystem() }
}

nonisolated public struct _DefaultFocusModifier: ViewModifier {
    let prefers: Bool
    let namespace: Namespace.ID?
    public typealias Body = Never

    public static func _makeView(
        modifier: _GraphValue<_DefaultFocusModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return body(_Graph(), inputs)
    }
}

extension View {
    nonisolated public func _prefersDefaultFocus(_ prefersDefaultFocus: Bool = true) -> some View {
        return modifier(_DefaultFocusModifier(prefers: prefersDefaultFocus, namespace: nil))
    }

    nonisolated public func _prefersDefaultFocus(
        _ prefersDefaultFocus: Bool, in namespace: Namespace.ID
    ) -> some View {
        return modifier(_DefaultFocusModifier(prefers: prefersDefaultFocus, namespace: namespace))
    }
}

nonisolated public struct _FocusableModifier: ViewModifier {
    public typealias Body = Never

    public static func _makeView(
        modifier: _GraphValue<_FocusableModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return body(_Graph(), inputs)
    }
}

nonisolated public struct _DigitalCrownModifier: ViewModifier {
    public typealias Body = Never

    public static func _makeView(
        modifier: _GraphValue<_DigitalCrownModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return body(_Graph(), inputs)
    }
}

nonisolated public struct _DraggingModifier: ViewModifier {
    public typealias Body = Never

    public static func _makeView(
        modifier: _GraphValue<_DraggingModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return body(_Graph(), inputs)
    }
}

public struct _EventDebugTriggers: OptionSet, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }

    public static let responders = Self(rawValue: 1)
    public static let sendEvents = Self(rawValue: 2)
    public static let eventBindings = Self(rawValue: 4)
    public static let eventPhases = Self(rawValue: 8)
    public static let gestures = Self(rawValue: 16)
    public static let hitTest = Self(rawValue: 32)
    public static let all: Self = [.responders, .sendEvents, .eventBindings, .eventPhases, .gestures, .hitTest]
}
