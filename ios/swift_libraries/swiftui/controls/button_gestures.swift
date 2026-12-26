// Adapts button press events to the gesture protocol.
//
// Used by views that add a button action to existing content.
// Uses the same touch recognition as styled buttons.
//
// Main parts, in order: the button gesture and its view modifier.

import CoreGraphics

nonisolated public struct _ButtonGesture: Gesture {
    @preconcurrency public var action: @MainActor () -> Void
    @preconcurrency public var pressingAction: (@MainActor (Bool) -> Void)?
    public typealias Value = Void
    public typealias Body = Never

    @preconcurrency nonisolated public init(
        action: @escaping @MainActor () -> Void, pressing: (@MainActor (Bool) -> Void)? = nil
    ) {
        (self.action, pressingAction) = (action, pressing)
    }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Void> {
        let value = gesture.value
        var ended = false
        let press = ActiveTouch.press(down: {
            onMain { value.pressingAction?(true) }
        }, up: {
            ended = true
            onMain { value.pressingAction?(false) }
            inputs.node.updates.afterwards { onMain { value.action() } }
        }, cancel: {
            onMain { value.pressingAction?(false) }
        })
        return _GestureOutputs(receive: { sample in
            press.receive(sample)
            if ended { return .ended(()) }
            return press.isActive ? .waiting : .failed
        }, reset: { press.stop() })
    }
}

extension View {
    nonisolated public func _onButtonGesture(
        pressing: (@MainActor (Bool) -> Void)? = nil, perform: @escaping @MainActor () -> Void
    ) -> some View {
        return gesture(_ButtonGesture(action: perform, pressing: pressing))
    }
}
