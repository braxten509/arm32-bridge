// Axes that rotations turn around
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension RotationAxis3D {
    public var simd: simd_double3 {
        get { vector }
        set { vector = newValue }
    }

    public init(_ source: simd_packed_double4) {
        self.init(x: source.x, y: source.y, z: source.z)
    }

    public init(_ xyz: simd_float3) {
        self.init(x: Double(xyz.x), y: Double(xyz.y), z: Double(xyz.z))
    }

    public init<T>(x: T, y: T, z: T) where T : BinaryFloatingPoint {
        self.init(x: Double(x), y: Double(y), z: Double(z))
    }

    public init(_ axis: RotationAxis3DFloat) {
        self.init(x: Double(axis.x), y: Double(axis.y), z: Double(axis.z))
    }

    public static let x: RotationAxis3D = RotationAxis3D(x: 1, y: 0, z: 0)

    public static let y: RotationAxis3D = RotationAxis3D(x: 0, y: 1, z: 0)

    public static let z: RotationAxis3D = RotationAxis3D(x: 0, y: 0, z: 1)

    public static let xy: RotationAxis3D = RotationAxis3D(x: 1, y: 1, z: 0)

    public static let yz: RotationAxis3D = RotationAxis3D(x: 0, y: 1, z: 1)

    public static let xz: RotationAxis3D = RotationAxis3D(x: 1, y: 0, z: 1)

    public static let xyz: RotationAxis3D = RotationAxis3D(x: 1, y: 1, z: 1)

    public init(x: Double = 0, y: Double = 0, z: Double = 0) {
        self.init()
        vector = simd_double3(x, y, z)
    }

    public var x: Double {
        get { vector.x }
        set { vector.x = newValue }
    }

    public var y: Double {
        get { vector.y }
        set { vector.y = newValue }
    }

    public var z: Double {
        get { vector.z }
        set { vector.z = newValue }
    }

    public init(_ xyz: simd_double3) {
        self.init(x: xyz.x, y: xyz.y, z: xyz.z)
    }

    public init(_ xyz: Vector3D) {
        self.init(x: xyz.x, y: xyz.y, z: xyz.z)
    }

    public static func == (lhs: RotationAxis3D, rhs: RotationAxis3D) -> Bool {
        return lhs.x == rhs.x && lhs.y == rhs.y && lhs.z == rhs.z
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: RotationAxis3DCodingKeys.self)
        try values.encode(x, forKey: .x)
        try values.encode(y, forKey: .y)
        try values.encode(z, forKey: .z)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: RotationAxis3DCodingKeys.self)
        let x = try values.decode(Double.self, forKey: .x)
        let y = try values.decode(Double.self, forKey: .y)
        let z = try values.decode(Double.self, forKey: .z)
        self.init(x: x, y: y, z: z)
    }

    public var description: String {
        "(x: \(x), y: \(y), z: \(z))"
    }

    public var customMirror: Mirror {
        return Mirror(
            self, children: ["x": x, "y": y, "z": z],
            displayStyle: .struct)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(x)
        hasher.combine(y)
        hasher.combine(z)
    }
}

private enum RotationAxis3DCodingKeys: String, CodingKey {
    case x, y, z
}
