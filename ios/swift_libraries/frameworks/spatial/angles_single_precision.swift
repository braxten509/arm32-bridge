// Angles kept in radians, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Angle2DFloat {
    public init<T: BinaryFloatingPoint>(radians: T) {
        self.init(radians: Float(radians))
    }

    public init<T: BinaryFloatingPoint>(degrees: T) {
        self.init(degrees: Float(degrees))
    }

    public init(degrees: Float) {
        self.init(radians: degrees * .pi / 180)
    }

    public var degrees: Float {
        radians * 180 / .pi
    }

    public static func radians(_ radians: Float) -> Angle2DFloat {
        Angle2DFloat(radians: radians)
    }

    public static func degrees(_ degrees: Float) -> Angle2DFloat {
        Angle2DFloat(degrees: degrees)
    }

    public static func == (lhs: Angle2DFloat, rhs: Angle2DFloat) -> Bool {
        lhs.radians == rhs.radians
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: Angle2DFloatCodingKeys.self)
        try values.encode(radians, forKey: .radians)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: Angle2DFloatCodingKeys.self)
        self.init(radians: try values.decode(Float.self, forKey: .radians))
    }

    public var description: String {
        "(radians: \(radians))"
    }

    public var customMirror: Mirror {
        Mirror(self, children: ["radians": radians], displayStyle: .struct)
    }

    public var normalized: Angle2DFloat {
        Angle2DFloat(radians: Foundation.atan2(Foundation.sin(radians), Foundation.cos(radians)))
    }

    public static func acos(_ x: Float) -> Angle2DFloat {
        Angle2DFloat(radians: Foundation.acos(x))
    }

    public static func asin(_ x: Float) -> Angle2DFloat {
        Angle2DFloat(radians: Foundation.asin(x))
    }

    public static func atan(_ x: Float) -> Angle2DFloat {
        Angle2DFloat(radians: Foundation.atan(x))
    }

    public static func acosh(_ x: Float) -> Angle2DFloat {
        Angle2DFloat(radians: Foundation.acosh(x))
    }

    public static func asinh(_ x: Float) -> Angle2DFloat {
        Angle2DFloat(radians: Foundation.asinh(x))
    }

    public static func atanh(_ x: Float) -> Angle2DFloat {
        Angle2DFloat(radians: Foundation.atanh(x))
    }

    public static func atan2(y: Float, x: Float) -> Angle2DFloat {
        Angle2DFloat(radians: Foundation.atan2(y, x))
    }

    public static func < (lhs: Angle2DFloat, rhs: Angle2DFloat) -> Bool {
        lhs.radians < rhs.radians
    }

    public static prefix func - (angle: Angle2DFloat) -> Angle2DFloat {
        Angle2DFloat(radians: -angle.radians)
    }

    public static prefix func + (angle: Angle2DFloat) -> Angle2DFloat {
        angle
    }

    public static func + (lhs: Angle2DFloat, rhs: Angle2DFloat) -> Angle2DFloat {
        Angle2DFloat(radians: lhs.radians + rhs.radians)
    }

    public static func += (lhs: inout Angle2DFloat, rhs: Angle2DFloat) {
        lhs = lhs + rhs
    }

    public static func - (lhs: Angle2DFloat, rhs: Angle2DFloat) -> Angle2DFloat {
        Angle2DFloat(radians: lhs.radians - rhs.radians)
    }

    public static func -= (lhs: inout Angle2DFloat, rhs: Angle2DFloat) {
        lhs = lhs - rhs
    }

    public init(_ angle: Angle2D) {
        self.init(radians: Float(angle.radians))
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(radians)
    }
}

private enum Angle2DFloatCodingKeys: String, CodingKey {
    case radians
}
