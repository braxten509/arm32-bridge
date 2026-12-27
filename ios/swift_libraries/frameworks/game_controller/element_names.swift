// The typed names of a controller's buttons, sticks, pads, axes and switches.
//
// Used by games that look an element up by name, and by the element collection.
// Uses the same text Apple's controllers report for each name.
//
// Main parts, in order: what a typed name is, the five name types, and the older plain names.

@_exported import GameController
import Foundation

public protocol GCPhysicalInputElementTypedName: Hashable, RawRepresentable, Sendable where RawValue == String {
    associatedtype PhysicalInputElement: GCPhysicalInputElement
}

public struct GCPhysicalInputElementName: RawRepresentable, Hashable, Sendable {
    private let name: String

    public init(rawValue: String) { name = rawValue }

    public var rawValue: String { name }
}

extension GCPhysicalInputElementName: GCPhysicalInputElementTypedName {
    public typealias PhysicalInputElement = GCPhysicalInputElement
}

public struct GCAxisElementName: RawRepresentable, Hashable, Sendable {
    private let name: String

    public init(rawValue: String) { name = rawValue }

    public var rawValue: String { name }
}

extension GCAxisElementName: GCPhysicalInputElementTypedName {
    public typealias PhysicalInputElement = GCAxisElement
}

public struct GCSwitchElementName: RawRepresentable, Hashable, Sendable {
    private let name: String

    public init(rawValue: String) { name = rawValue }

    public var rawValue: String { name }
}

extension GCSwitchElementName: GCPhysicalInputElementTypedName {
    public typealias PhysicalInputElement = GCSwitchElement
}

public struct GCDirectionPadElementName: RawRepresentable, Hashable, Sendable {
    private let name: String

    public init(rawValue: String) { name = rawValue }

    public var rawValue: String { name }

    public static let directionPad = GCDirectionPadElementName(rawValue: "Direction Pad")
    public static let thumbstick = GCDirectionPadElementName(rawValue: "Thumbstick")
    public static let leftThumbstick = GCDirectionPadElementName(rawValue: "Left Thumbstick")
    public static let rightThumbstick = GCDirectionPadElementName(rawValue: "Right Thumbstick")
}

extension GCDirectionPadElementName: GCPhysicalInputElementTypedName {
    public typealias PhysicalInputElement = GCDirectionPadElement
}

public struct GCButtonElementName: RawRepresentable, Hashable, Sendable {
    private let name: String

    public init(rawValue: String) { name = rawValue }

    public var rawValue: String { name }

    public static let a = GCButtonElementName(rawValue: "Button A")
    public static let b = GCButtonElementName(rawValue: "Button B")
    public static let x = GCButtonElementName(rawValue: "Button X")
    public static let y = GCButtonElementName(rawValue: "Button Y")
    public static let grip = GCButtonElementName(rawValue: "Grip")
    public static let leftShoulder = GCButtonElementName(rawValue: "Left Shoulder")
    public static let rightShoulder = GCButtonElementName(rawValue: "Right Shoulder")
    public static let leftBumper = GCButtonElementName(rawValue: "Left Bumper")
    public static let rightBumper = GCButtonElementName(rawValue: "Right Bumper")
    public static let trigger = GCButtonElementName(rawValue: "Trigger")
    public static let leftTrigger = GCButtonElementName(rawValue: "Left Trigger")
    public static let rightTrigger = GCButtonElementName(rawValue: "Right Trigger")
    public static let leftSideButton = GCButtonElementName(rawValue: "Left Side Button")
    public static let rightSideButton = GCButtonElementName(rawValue: "Right Side Button")
    public static let thumbstickButton = GCButtonElementName(rawValue: "Thumbstick Button")
    public static let leftThumbstickButton = GCButtonElementName(rawValue: "Left Thumbstick Button")
    public static let rightThumbstickButton = GCButtonElementName(rawValue: "Right Thumbstick Button")

    public static func backLeftButton(position: Int) -> GCButtonElementName {
        GCButtonElementName(rawValue: "Back Left Button \(position)")
    }

    public static func backRightButton(position: Int) -> GCButtonElementName {
        GCButtonElementName(rawValue: "Back Right Button \(position)")
    }

    public static let home = GCButtonElementName(rawValue: "Button Home")
    public static let menu = GCButtonElementName(rawValue: "Button Menu")
    public static let options = GCButtonElementName(rawValue: "Button Options")
    public static let share = GCButtonElementName(rawValue: "Button Share")

    public static func arcadeButton(row: Int, column: Int) -> GCButtonElementName {
        GCButtonElementName(rawValue: "Arcade Button \(row) \(column)")
    }
}

extension GCButtonElementName: GCPhysicalInputElementTypedName {
    public typealias PhysicalInputElement = GCButtonElement
}
