// Vectors in three dimensions.
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: making them, vector math, arithmetic, equality and coding.

import Foundation
import simd
@_exported import Spatial

extension Vector3D: @unchecked @retroactive Sendable {}

extension Vector3D {
    public static let right = Vector3D(x: 1)
    public static let up = Vector3D(y: 1)
    public static let forward = Vector3D(z: 1)

    public init(x: Double = 0, y: Double = 0, z: Double = 0) {
        self.init(simd_double3(x, y, z))
    }

    public init(_ xyz: simd_double3) {
        self.init()
        vector = xyz
    }

    public init(_ other: Point3D) {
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

    public func dot(_ other: Vector3D) -> Double { simd_dot(vector, other.vector) }

    public func cross(_ other: Vector3D) -> Vector3D { Vector3D(simd_cross(vector, other.vector)) }

    public var lengthSquared: Double { simd_length_squared(vector) }

    public var length: Double { simd_length(vector) }

    public var normalized: Vector3D {
        length == 0 ? self : Vector3D(vector / length)
    }

    public mutating func normalize() { self = normalized }

    // The part of this vector that lies along the other one.
    public func projected(_ other: Vector3D) -> Vector3D {
        let size = other.lengthSquared
        return size == 0 ? Vector3D() : Vector3D(other.vector * (dot(other) / size))
    }

    public func reflected(_ normal: Vector3D) -> Vector3D {
        let unit = normal.normalized
        return Vector3D(vector - unit.vector * (2 * dot(unit)))
    }

    public func scaledBy(x: Double = 1, y: Double = 1, z: Double = 1) -> Vector3D {
        Vector3D(vector * simd_double3(x, y, z))
    }

    public func scaled(by size: Size3D) -> Vector3D { Vector3D(vector * size.vector) }

    public func uniformlyScaled(by scale: Double) -> Vector3D { Vector3D(vector * scale) }

    public static func lerp(from: Vector3D, to: Vector3D, t: Vector3D) -> Vector3D {
        Vector3D(from.vector + (to.vector - from.vector) * t.vector)
    }

    public static func smoothstep(edge0: Vector3D, edge1: Vector3D, x: Vector3D) -> Vector3D {
        let raw = (x.vector - edge0.vector) / (edge1.vector - edge0.vector)
        let part = simd_clamp(raw, simd_double3(repeating: 0), simd_double3(repeating: 1))
        return Vector3D(part * part * (simd_double3(repeating: 3) - 2 * part))
    }

    public static func + (lhs: Vector3D, rhs: Vector3D) -> Vector3D { Vector3D(lhs.vector + rhs.vector) }

    public static func += (lhs: inout Vector3D, rhs: Vector3D) { lhs = Vector3D(lhs.vector + rhs.vector) }

    public static func + (lhs: Size3D, rhs: Vector3D) -> Size3D { Size3D(lhs.vector + rhs.vector) }

    public static func + (lhs: Vector3D, rhs: Size3D) -> Size3D { Size3D(lhs.vector + rhs.vector) }

    public static func - (lhs: Vector3D, rhs: Vector3D) -> Vector3D { Vector3D(lhs.vector - rhs.vector) }

    public static func -= (lhs: inout Vector3D, rhs: Vector3D) { lhs = Vector3D(lhs.vector - rhs.vector) }

    public static func - (lhs: Size3D, rhs: Vector3D) -> Size3D { Size3D(lhs.vector - rhs.vector) }

    public static func - (lhs: Vector3D, rhs: Size3D) -> Size3D { Size3D(lhs.vector - rhs.vector) }

    public static prefix func - (value: Vector3D) -> Vector3D { Vector3D(-value.vector) }

    public static func * (lhs: Double, rhs: Vector3D) -> Vector3D { Vector3D(lhs * rhs.vector) }

    public static func * (lhs: Vector3D, rhs: Double) -> Vector3D { Vector3D(lhs.vector * rhs) }

    public static func *= (lhs: inout Vector3D, rhs: Double) { lhs = Vector3D(lhs.vector * rhs) }

    public static func / (lhs: Vector3D, rhs: Double) -> Vector3D { Vector3D(lhs.vector / rhs) }

    public static func /= (lhs: inout Vector3D, rhs: Double) { lhs = Vector3D(lhs.vector / rhs) }
}

extension Vector3D: @retroactive AdditiveArithmetic {
    public static var zero: Vector3D { Vector3D() }
}

extension Vector3D: @retroactive Equatable {
    public static func == (lhs: Vector3D, rhs: Vector3D) -> Bool {
        lhs.x == rhs.x && lhs.y == rhs.y && lhs.z == rhs.z
    }
}

extension Vector3D: @retroactive Hashable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(x)
        hasher.combine(y)
        hasher.combine(z)
    }
}

extension Vector3D: @retroactive Codable {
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

extension Vector3D: @retroactive CustomStringConvertible {
    public var description: String {
        "(x: \(x), y: \(y), z: \(z))"
    }
}

extension Vector3D: @retroactive CustomReflectable {
    public var customMirror: Mirror {
        Mirror(self, children: ["x": x, "y": y, "z": z], displayStyle: .struct)
    }
}
