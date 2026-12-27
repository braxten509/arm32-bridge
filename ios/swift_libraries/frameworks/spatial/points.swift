// Points in three dimensions.
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: making them, arithmetic, equality, coding and description.

import Foundation
import simd
@_exported import Spatial

extension Point3D: @unchecked @retroactive Sendable {}

extension Point3D {
    public init(x: Double = 0, y: Double = 0, z: Double = 0) {
        self.init(simd_double3(x, y, z))
    }

    public init(_ xyz: simd_double3) {
        self.init()
        vector = xyz
    }

    public init(_ other: Vector3D) {
        self.init(other.vector)
    }

    public init(_ other: Size3D) {
        self.init(other.vector)
    }

    public var simd: simd_double3 {
        get { vector }
        set { vector = newValue }
    }

    public init(_ xyz: simd_float3) {
        self.init(simd_double3(Double(xyz.x), Double(xyz.y), Double(xyz.z)))
    }

    public init<T: BinaryFloatingPoint>(x: T, y: T, z: T) {
        self.init(x: Double(x), y: Double(y), z: Double(z))
    }

    public var origin: Point3D { self }

    public func isApproximatelyEqual(to other: Point3D, tolerance: Double = sqrt(.ulpOfOne)) -> Bool {
        simd_reduce_max(simd_abs(vector - other.vector)) <= tolerance
    }

    public static func + (lhs: Point3D, rhs: Size3D) -> Point3D { Point3D(lhs.vector + rhs.vector) }

    public static func += (lhs: inout Point3D, rhs: Size3D) { lhs = Point3D(lhs.vector + rhs.vector) }

    public static func + (lhs: Size3D, rhs: Point3D) -> Point3D { Point3D(lhs.vector + rhs.vector) }

    public static func + (lhs: Point3D, rhs: Vector3D) -> Point3D { Point3D(lhs.vector + rhs.vector) }

    public static func += (lhs: inout Point3D, rhs: Vector3D) { lhs = Point3D(lhs.vector + rhs.vector) }

    public static func + (lhs: Vector3D, rhs: Point3D) -> Point3D { Point3D(lhs.vector + rhs.vector) }

    public static func - (lhs: Point3D, rhs: Size3D) -> Point3D { Point3D(lhs.vector - rhs.vector) }

    public static func -= (lhs: inout Point3D, rhs: Size3D) { lhs = Point3D(lhs.vector - rhs.vector) }

    public static func - (lhs: Size3D, rhs: Point3D) -> Point3D { Point3D(lhs.vector - rhs.vector) }

    public static func - (lhs: Point3D, rhs: Vector3D) -> Point3D { Point3D(lhs.vector - rhs.vector) }

    public static func -= (lhs: inout Point3D, rhs: Vector3D) { lhs = Point3D(lhs.vector - rhs.vector) }

    public static func - (lhs: Vector3D, rhs: Point3D) -> Point3D { Point3D(lhs.vector - rhs.vector) }

    public static func - (lhs: Point3D, rhs: Point3D) -> Vector3D { Vector3D(lhs.vector - rhs.vector) }

    public static prefix func - (value: Point3D) -> Point3D { Point3D(-value.vector) }

    public static func * (lhs: Double, rhs: Point3D) -> Point3D { Point3D(lhs * rhs.vector) }

    public static func * (lhs: Point3D, rhs: Double) -> Point3D { Point3D(lhs.vector * rhs) }

    public static func *= (lhs: inout Point3D, rhs: Double) { lhs = Point3D(lhs.vector * rhs) }

    public static func / (lhs: Point3D, rhs: Double) -> Point3D { Point3D(lhs.vector / rhs) }

    public static func /= (lhs: inout Point3D, rhs: Double) { lhs = Point3D(lhs.vector / rhs) }
}

extension Point3D: @retroactive Equatable {
    public static func == (lhs: Point3D, rhs: Point3D) -> Bool {
        lhs.x == rhs.x && lhs.y == rhs.y && lhs.z == rhs.z
    }
}

extension Point3D: @retroactive Hashable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(x)
        hasher.combine(y)
        hasher.combine(z)
    }
}

extension Point3D: @retroactive Codable {
    private enum CodingKeys: String, CodingKey {
        case x, y, z
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            x: try values.decode(Double.self, forKey: .x),
            y: try values.decode(Double.self, forKey: .y),
            z: try values.decode(Double.self, forKey: .z))
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encode(x, forKey: .x)
        try values.encode(y, forKey: .y)
        try values.encode(z, forKey: .z)
    }
}

extension Point3D: @retroactive CustomStringConvertible {
    public var description: String {
        "(x: \(x), y: \(y), z: \(z))"
    }
}

extension Point3D: @retroactive CustomReflectable {
    public var customMirror: Mirror {
        Mirror(self, children: ["x": x, "y": y, "z": z], displayStyle: .struct)
    }
}
