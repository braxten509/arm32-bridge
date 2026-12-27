// The less common choices a drag gesture can be made with, and the options gestures are built with.
//
// Used by programs whose compiled code names these calls.
// Uses the drag gesture, which reads the directions and the holding time.
//
// Main parts, in order: input devices, the drag gesture's makers, and gesture building.

import CoreGraphics

public struct GestureInputDevices_v1: OptionSet {
    public let rawValue: Int8
    public init(rawValue: Int8) { self.rawValue = rawValue }

    public static let touch = Self(rawValue: 1)
    public static let pencil = Self(rawValue: 2)
    public static let pointer = Self(rawValue: 4)
    public static let indirect = Self(rawValue: 8)
    public static let all: Self = [.touch, .pencil, .pointer, .indirect]
}

extension GestureInputKinds {
    public init(_ devices: GestureInputDevices_v1) {
        self.init()
        if devices.contains(.touch) { insert(.directTouch) }
        if devices.contains(.pencil) { insert(.pencil) }
        if devices.contains(.pointer) { insert(.pointer) }
        if devices.contains(.indirect) { insert(.indirectTouch) }
    }
}

extension DragGesture {
    public init(
        minimumDistance: CGFloat, coordinateSpace: some CoordinateSpaceProtocol, allowedDirections: _EventDirections
    ) {
        self.init(minimumDistance: minimumDistance, coordinateSpace: coordinateSpace.coordinateSpace)
        directions = allowedDirections
    }

    public init(
        minimumDistance: CGFloat, coordinateSpace: some CoordinateSpaceProtocol, allowedDirections: _EventDirections,
        inputDevices: GestureInputDevices_v1
    ) {
        self.init(
            minimumDistance: minimumDistance, coordinateSpace: coordinateSpace,
            allowedDirections: allowedDirections)
        kinds = GestureInputKinds(inputDevices)
    }

    public init(
        minimumDistance: CGFloat, minimumDuration: Double, coordinateSpace: some CoordinateSpaceProtocol,
        allowedDirections: _EventDirections, inputDevices: GestureInputDevices_v1
    ) {
        self.init(
            minimumDistance: minimumDistance, coordinateSpace: coordinateSpace,
            allowedDirections: allowedDirections, inputDevices: inputDevices)
        holdDuration = minimumDuration
    }

    public init(
        minimumDistance: CGFloat, minimumDuration: Double, coordinateSpace: some CoordinateSpaceProtocol,
        allowedDirections: _EventDirections, inputKinds: GestureInputKinds
    ) {
        self.init(
            minimumDistance: minimumDistance, coordinateSpace: coordinateSpace,
            allowedDirections: allowedDirections)
        holdDuration = minimumDuration
        kinds = inputKinds
    }
}

extension _GestureInputs {
    public struct Options: OptionSet {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }

        public static let preconvertedEventLocations = Self(rawValue: 1)
        public static let skipCombiners = Self(rawValue: 2)
        public static let allowsIncompleteEventSequences = Self(rawValue: 4)
        public static let includeDebugOutput = Self(rawValue: 8)
        public static let hasChangedCallbacks = Self(rawValue: 16)
        public static let gestureGraph = Self(rawValue: 32)
    }
}

extension Gesture {
    nonisolated public static func makeDebuggableGesture(
        gesture: _GraphValue<Self>, inputs: _GestureInputs
    ) -> _GestureOutputs<Value> {
        return _makeGesture(gesture: gesture, inputs: inputs)
    }
}
