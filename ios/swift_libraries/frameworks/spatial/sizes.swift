// Sizes in three dimensions.
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: making them, arithmetic, containment, equality and coding.

import Foundation
import simd
@_exported import Spatial

extension Size3D: @unchecked @retroactive Sendable {}

extension Size3D {
    public static let one = Size3D(width: 1, height: 1, depth: 1)

    public init(width: Double = 0, height: Double = 0, depth: Double = 0) {
        self.init(simd_double3(width, height, depth))
    }

    public init(_ xyz: simd_double3) {
        self.init()
        vector = xyz
    }

    public init(_ other: Point3D) {
        self.init(other.vector)
    }

    public init(_ other: Vector3D) {
        self.init(other.vector)
    }

    public var simd: simd_double3 {
        get { vector }
        set { vector = newValue }
    }

    public init(_ xyz: simd_float3) {
        self.init(simd_double3(Double(xyz.x), Double(xyz.y), Double(xyz.z)))
    }

    public init<T: BinaryFloatingPoint>(width: T, height: T, depth: T) {
        self.init(width: Double(width), height: Double(height), depth: Double(depth))
    }

    public func scaledBy(x: Double = 1, y: Double = 1, z: Double = 1) -> Size3D {
        Size3D(vector * simd_double3(x, y, z))
    }

    public var size: Size3D { self }

    public func contains(anyOf points: [Point3D]) -> Bool {
        points.contains { point in
            simd_reduce_min(point.vector) >= 0 && simd_reduce_min(vector - point.vector) >= 0
        }
    }

    public func containsAny(of points: [Point3D]) -> Bool { contains(anyOf: points) }

    public func intersection(_ other: Size3D) -> Size3D? {
        let shared = Size3D(simd_min(vector, other.vector))
        return shared == Size3D() ? nil : shared
    }

    public static func + (lhs: Size3D, rhs: Size3D) -> Size3D { Size3D(lhs.vector + rhs.vector) }

    public static func += (lhs: inout Size3D, rhs: Size3D) { lhs = Size3D(lhs.vector + rhs.vector) }

    public static func - (lhs: Size3D, rhs: Size3D) -> Size3D { Size3D(lhs.vector - rhs.vector) }

    public static func -= (lhs: inout Size3D, rhs: Size3D) { lhs = Size3D(lhs.vector - rhs.vector) }

    public static func += (lhs: inout Size3D, rhs: Vector3D) { lhs = Size3D(lhs.vector + rhs.vector) }

    public static func -= (lhs: inout Size3D, rhs: Vector3D) { lhs = Size3D(lhs.vector - rhs.vector) }

    public static prefix func - (value: Size3D) -> Size3D { Size3D(-value.vector) }

    public static func * (lhs: Double, rhs: Size3D) -> Size3D { Size3D(lhs * rhs.vector) }

    public static func * (lhs: Size3D, rhs: Double) -> Size3D { Size3D(lhs.vector * rhs) }

    public static func *= (lhs: inout Size3D, rhs: Double) { lhs = Size3D(lhs.vector * rhs) }

    public static func / (lhs: Size3D, rhs: Double) -> Size3D { Size3D(lhs.vector / rhs) }

    public static func /= (lhs: inout Size3D, rhs: Double) { lhs = Size3D(lhs.vector / rhs) }
}

extension Size3D: @retroactive AdditiveArithmetic {
    public static var zero: Size3D { Size3D() }
}

extension Size3D: @retroactive Equatable {
    public static func == (lhs: Size3D, rhs: Size3D) -> Bool {
        lhs.width == rhs.width && lhs.height == rhs.height && lhs.depth == rhs.depth
    }
}

extension Size3D: @retroactive Hashable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(width)
        hasher.combine(height)
        hasher.combine(depth)
    }
}

extension Size3D: @retroactive Codable {
    private enum CodingKeys: String, CodingKey {
        case width, height, depth
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            width: try values.decode(Double.self, forKey: .width),
            height: try values.decode(Double.self, forKey: .height),
            depth: try values.decode(Double.self, forKey: .depth))
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encode(width, forKey: .width)
        try values.encode(height, forKey: .height)
        try values.encode(depth, forKey: .depth)
    }
}

extension Size3D: @retroactive CustomStringConvertible {
    public var description: String {
        "(width: \(width), height: \(height), depth: \(depth))"
    }
}

extension Size3D: @retroactive CustomReflectable {
    public var customMirror: Mirror {
        Mirror(self, children: ["width": width, "height": height, "depth": depth], displayStyle: .struct)
    }
}
