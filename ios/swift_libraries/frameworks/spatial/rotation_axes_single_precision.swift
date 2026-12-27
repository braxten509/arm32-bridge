// Axes that rotations turn around, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension RotationAxis3DFloat {
    public init(_ source: simd_packed_float4) {
        self.init(x: source.x, y: source.y, z: source.z)
    }

    public static let x: RotationAxis3DFloat = RotationAxis3DFloat(x: 1, y: 0, z: 0)

    public static let y: RotationAxis3DFloat = RotationAxis3DFloat(x: 0, y: 1, z: 0)

    public static let z: RotationAxis3DFloat = RotationAxis3DFloat(x: 0, y: 0, z: 1)

    public static let xy: RotationAxis3DFloat = RotationAxis3DFloat(x: 1, y: 1, z: 0)

    public static let yz: RotationAxis3DFloat = RotationAxis3DFloat(x: 0, y: 1, z: 1)

    public static let xz: RotationAxis3DFloat = RotationAxis3DFloat(x: 1, y: 0, z: 1)

    public static let xyz: RotationAxis3DFloat = RotationAxis3DFloat(x: 1, y: 1, z: 1)

    public init(x: Float = 0, y: Float = 0, z: Float = 0) {
        self.init()
        vector = simd_float3(x, y, z)
    }

    public var x: Float {
        get { vector.x }
        set { vector.x = newValue }
    }

    public var y: Float {
        get { vector.y }
        set { vector.y = newValue }
    }

    public var z: Float {
        get { vector.z }
        set { vector.z = newValue }
    }

    public init(_ xyz: simd_float3) {
        self.init(x: xyz.x, y: xyz.y, z: xyz.z)
    }

    public init(_ xyz: Vector3DFloat) {
        self.init(x: xyz.x, y: xyz.y, z: xyz.z)
    }

    public static func == (lhs: RotationAxis3DFloat, rhs: RotationAxis3DFloat) -> Bool {
        return lhs.x == rhs.x && lhs.y == rhs.y && lhs.z == rhs.z
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: RotationAxis3DFloatCodingKeys.self)
        try values.encode(x, forKey: .x)
        try values.encode(y, forKey: .y)
        try values.encode(z, forKey: .z)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: RotationAxis3DFloatCodingKeys.self)
        let x = try values.decode(Float.self, forKey: .x)
        let y = try values.decode(Float.self, forKey: .y)
        let z = try values.decode(Float.self, forKey: .z)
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

    public init(_ xyz: simd_double3) {
        self.init(x: Float(xyz.x), y: Float(xyz.y), z: Float(xyz.z))
    }

    public init<T>(x: T, y: T, z: T) where T : BinaryFloatingPoint {
        self.init(x: Float(x), y: Float(y), z: Float(z))
    }

    public init(_ axis: RotationAxis3D) {
        self.init(x: Float(axis.x), y: Float(axis.y), z: Float(axis.z))
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(x)
        hasher.combine(y)
        hasher.combine(z)
    }
}

private enum RotationAxis3DFloatCodingKeys: String, CodingKey {
    case x, y, z
}
