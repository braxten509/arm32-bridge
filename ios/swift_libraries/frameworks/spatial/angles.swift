// Angles kept in radians.
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: making them, arithmetic, the inverse functions, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Angle2D: @unchecked @retroactive Sendable {}

extension Angle2D {
    public init(degrees: Double) {
        self.init(radians: degrees * .pi / 180)
    }

    public init<T: BinaryFloatingPoint>(radians: T) {
        self.init(radians: Double(radians))
    }

    public init<T: BinaryFloatingPoint>(degrees: T) {
        self.init(degrees: Double(degrees))
    }

    public static func radians(_ radians: Double) -> Angle2D { Angle2D(radians: radians) }

    public static func degrees(_ degrees: Double) -> Angle2D { Angle2D(degrees: degrees) }

    // The same direction as an angle from minus half a turn to half a turn.
    public var normalized: Angle2D {
        Angle2D(radians: Foundation.atan2(Swift._sin(radians), Swift._cos(radians)))
    }

    public static func acos(_ x: Double) -> Angle2D { Angle2D(radians: Foundation.acos(x)) }

    public static func asin(_ x: Double) -> Angle2D { Angle2D(radians: Foundation.asin(x)) }

    public static func atan(_ x: Double) -> Angle2D { Angle2D(radians: Foundation.atan(x)) }

    public static func acosh(_ x: Double) -> Angle2D { Angle2D(radians: Foundation.acosh(x)) }

    public static func asinh(_ x: Double) -> Angle2D { Angle2D(radians: Foundation.asinh(x)) }

    public static func atanh(_ x: Double) -> Angle2D { Angle2D(radians: Foundation.atanh(x)) }

    public static func atan2(y: Double, x: Double) -> Angle2D { Angle2D(radians: Foundation.atan2(y, x)) }

    public static prefix func - (angle: Angle2D) -> Angle2D { Angle2D(radians: -angle.radians) }

    public static prefix func + (angle: Angle2D) -> Angle2D { angle }

    public static func + (lhs: Angle2D, rhs: Angle2D) -> Angle2D { Angle2D(radians: lhs.radians + rhs.radians) }

    public static func += (lhs: inout Angle2D, rhs: Angle2D) { lhs = lhs + rhs }

    public static func - (lhs: Angle2D, rhs: Angle2D) -> Angle2D { Angle2D(radians: lhs.radians - rhs.radians) }

    public static func -= (lhs: inout Angle2D, rhs: Angle2D) { lhs = lhs - rhs }
}

extension Angle2D: @retroactive AdditiveArithmetic {
    public static var zero: Angle2D { Angle2D(radians: 0.0) }
}

extension Angle2D: @retroactive Equatable, @retroactive Comparable {
    public static func == (lhs: Angle2D, rhs: Angle2D) -> Bool { lhs.radians == rhs.radians }

    public static func < (lhs: Angle2D, rhs: Angle2D) -> Bool { lhs.radians < rhs.radians }
}

extension Angle2D: @retroactive Hashable {
    public func hash(into hasher: inout Hasher) { hasher.combine(radians) }
}

extension Angle2D: @retroactive Codable {
    private enum CodingKeys: String, CodingKey {
        case radians
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        self.init(radians: try values.decode(Double.self, forKey: .radians))
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encode(radians, forKey: .radians)
    }
}

extension Angle2D: @retroactive CustomStringConvertible {
    public var description: String { "(radians: \(radians))" }
}

extension Angle2D: @retroactive CustomReflectable {
    public var customMirror: Mirror {
        Mirror(self, children: ["radians": radians], displayStyle: .struct)
    }
}
