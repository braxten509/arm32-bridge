// Small named choices: shear factors, dimension sets, axes, rotation paths and Euler angle orders.
//
// Used by games that shear, flip or turn spatial values.
// Uses the C value types of Spatial.
//
// Main parts, in order: shear factors, dimension sets, axes, rotation paths, angle orders.

import Foundation
import simd
@_exported import Spatial

public enum AxisWithFactors {
    case xAxis(yShearFactor: Double, zShearFactor: Double)
    case yAxis(xShearFactor: Double, zShearFactor: Double)
    case zAxis(xShearFactor: Double, yShearFactor: Double)
}

public enum AxisWithFactorsFloat {
    case xAxis(yShearFactor: Float, zShearFactor: Float)
    case yAxis(xShearFactor: Float, zShearFactor: Float)
    case zAxis(xShearFactor: Float, yShearFactor: Float)
}

public struct Dimension3DSet: OptionSet {
    public let rawValue: Int
    public static let x = Dimension3DSet(rawValue: 1)
    public static let y = Dimension3DSet(rawValue: 2)
    public static let z = Dimension3DSet(rawValue: 4)
    public static let all: Dimension3DSet = [.x, .y, .z]

    public init(rawValue: Int) {
        self.rawValue = rawValue
    }
}

extension Axis3D: @retroactive OptionSet {}

extension Axis3D {
    @inlinable public static var x: Axis3D { return __SPAxisX }
    @inlinable public static var y: Axis3D { return __SPAxisY }
    @inlinable public static var z: Axis3D { return __SPAxisZ }
}

private enum AxisCodingKeys: String, CodingKey {
    case rawValue
}

extension Axis3D: @retroactive Hashable, @retroactive Codable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(rawValue)
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: AxisCodingKeys.self)
        try values.encode(UInt32(rawValue), forKey: .rawValue)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: AxisCodingKeys.self)
        self.init(rawValue: try values.decode(UInt32.self, forKey: .rawValue))
    }
}

extension Rotation3D {
    public enum SlerpPath {
        case shortest
        case longest
        case automatic
    }
}

extension Rotation3D.SlerpPath: Sendable {}

extension EulerAngles {
    public typealias Order = __SPEulerAngleOrder
}

extension __SPEulerAngleOrder {
    // The C enumeration counts x, y, z and pitch, yaw, roll as one order, and z, x, y as the other.
    private static func order(_ number: UInt32) -> __SPEulerAngleOrder {
        return unsafeBitCast(number, to: __SPEulerAngleOrder.self)
    }

    public static let pitchYawRoll: __SPEulerAngleOrder = order(1)
    public static let xyz: __SPEulerAngleOrder = order(1)
    public static let zxy: __SPEulerAngleOrder = order(2)
}

extension __SPEulerAngleOrder: @retroactive CustomStringConvertible {
    public var description: String {
        return unsafeBitCast(self, to: UInt32.self) == 2 ? "zxy" : "xyz"
    }
}
