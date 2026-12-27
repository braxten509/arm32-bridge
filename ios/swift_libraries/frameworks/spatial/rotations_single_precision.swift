// Rotations kept as quaternions, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Rotation3DFloat {
    public init(axis: RotationAxis3DFloat, angle: Angle2DFloat) {
        let length = simd_length(axis.vector)
        if length == 0 {
            self.init()
        } else {
            self.init(quaternion: simd_quatf(angle: angle.radians, axis: axis.vector / length))
        }
    }

    public init(eye: Point3DFloat, target: Point3DFloat, up: Vector3DFloat = Vector3DFloat(x: 0, y: 1, z: 0)) {
        self.init(quaternion: spatialLook(forward: target.vector - eye.vector, up: up.vector))
    }

    public func applying(_ transform: ProjectiveTransform3DFloat) -> Rotation3DFloat {
        guard let turn = transform.rotation else { return self }
        return Rotation3DFloat(quaternion: turn.quaternion * quaternion)
    }

    public init(_ source: simd_packed_float4) {
        self.init(quaternion: simd_quatf(ix: source.x, iy: source.y, iz: source.z, r: source.w))
    }

    public init(_ quaternion: simd_quatd) {
        self.init(quaternion: simd_quatf(
            ix: Float(quaternion.imag.x), iy: Float(quaternion.imag.y), iz: Float(quaternion.imag.z),
            r: Float(quaternion.real)))
    }

    public static func * (lhs: Rotation3DFloat, rhs: Float) -> Rotation3DFloat {
        let path: Rotation3D.SlerpPath = lhs.quaternion.real >= 0 ? .shortest : .longest
        return Rotation3DFloat.slerp(from: Rotation3DFloat(), to: lhs, t: rhs, along: path)
    }

    public static func * (lhs: Float, rhs: Rotation3DFloat) -> Rotation3DFloat {
        rhs * lhs
    }

    public static func * (lhs: Rotation3DFloat, rhs: Rotation3DFloat) -> Rotation3DFloat {
        Rotation3DFloat(quaternion: lhs.quaternion * rhs.quaternion)
    }

    public static func *= (lhs: inout Rotation3DFloat, rhs: Rotation3DFloat) {
        lhs = lhs * rhs
    }

    public init(_ rotation: Rotation3D) {
        self.init(rotation.quaternion)
    }

    public init(angle: Angle2DFloat, axis: RotationAxis3DFloat) {
        self.init(axis: axis, angle: angle)
    }

    public init(forward: Vector3DFloat, up: Vector3DFloat) {
        self.init(quaternion: spatialLook(forward: forward.vector, up: up.vector))
    }

    public init(_ quaternion: simd_quatf) {
        self.init(quaternion: quaternion)
    }

    public var angle: Angle2DFloat {
        get {
            let turn = quaternion.vector
            let sine = simd_length(simd_float3(turn.x, turn.y, turn.z))
            return Angle2DFloat(radians: 2 * Foundation.atan2(sine, turn.w))
        }
        set { self = Rotation3DFloat(axis: axis, angle: newValue) }
    }

    public var axis: RotationAxis3DFloat {
        get {
            let turn = quaternion.vector
            let part = simd_float3(turn.x, turn.y, turn.z)
            let length = simd_length(part)
            return RotationAxis3DFloat(length == 0 ? simd_float3() : part / length)
        }
        set { self = Rotation3DFloat(axis: newValue, angle: angle) }
    }

    public init(
        position: Point3DFloat = Point3DFloat(x: 0, y: 0, z: 0), target: Point3DFloat,
        up: Vector3DFloat = Vector3DFloat(x: 0, y: 1, z: 0)
    ) {
        self.init(quaternion: spatialLook(forward: target.vector - position.vector, up: up.vector))
    }

    public init(forward: Vector3DFloat) {
        self.init(quaternion: spatialLook(forward: forward.vector, up: simd_float3(0, 1, 0)))
    }

    public init() {
        self.init(quaternion: simd_quatf(ix: 0, iy: 0, iz: 0, r: 1))
    }

    public func rotated(by rotation: Rotation3DFloat) -> Rotation3DFloat {
        Rotation3DFloat(quaternion: rotation.quaternion * quaternion)
    }

    public func rotated(by quaternion: simd_quatf) -> Rotation3DFloat {
        Rotation3DFloat(quaternion: quaternion * self.quaternion)
    }

    public static func slerp(
        from: Rotation3DFloat, to: Rotation3DFloat, t: Float, along path: Rotation3D.SlerpPath = .shortest
    ) -> Rotation3DFloat {
        let turn = path == .longest
            ? simd_slerp_longest(from.quaternion, to.quaternion, t)
            : simd_slerp(from.quaternion, to.quaternion, t)
        return Rotation3DFloat(quaternion: turn)
    }

    public static func spline(
        leftEndpoint r0: Rotation3DFloat, from r1: Rotation3DFloat, to r2: Rotation3DFloat,
        rightEndpoint r3: Rotation3DFloat, t: Float
    ) -> Rotation3DFloat {
        Rotation3DFloat(quaternion: simd_spline(r0.quaternion, r1.quaternion, r2.quaternion, r3.quaternion, t))
    }

    public func swingTwist(twistAxis: RotationAxis3DFloat) -> (swing: Rotation3DFloat, twist: Rotation3DFloat) {
        let turn = quaternion.vector
        let length = simd_length(twistAxis.vector)
        let unit = length == 0 ? simd_float3() : twistAxis.vector / length
        let along = unit * simd_dot(simd_float3(turn.x, turn.y, turn.z), unit)
        let size = (simd_length_squared(along) + turn.w * turn.w).squareRoot()
        let twist = size == 0 ? Rotation3DFloat() : Rotation3DFloat(quaternion: simd_quatf(
            ix: along.x / size, iy: along.y / size, iz: along.z / size, r: turn.w / size))
        return (Rotation3DFloat(quaternion: quaternion * twist.quaternion.inverse), twist)
    }

    public static func == (lhs: Rotation3DFloat, rhs: Rotation3DFloat) -> Bool {
        lhs.quaternion.vector == rhs.quaternion.vector
    }

    public func isApproximatelyEqual(to other: Rotation3DFloat, tolerance: Float = sqrt(.ulpOfOne)) -> Bool {
        let first = quaternion.vector
        let second = other.quaternion.vector
        // A quaternion and its negation turn things the same way.
        let apart = simd_reduce_max(simd_abs(first - second))
        let mirrored = simd_reduce_max(simd_abs(first + second))
        return Swift.min(apart, mirrored) <= tolerance
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: Rotation3DFloatCodingKeys.self)
        try values.encode(quaternion.vector, forKey: .vector)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: Rotation3DFloatCodingKeys.self)
        let vector = try values.decode(SIMD4<Float>.self, forKey: .vector)
        self.init(simd_quatf(vector: vector))
    }

    public var description: String {
        "(vector: \(quaternion.vector))"
    }

    public var customMirror: Mirror {
        Mirror(self, children: ["vector": quaternion.vector], displayStyle: .struct)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(quaternion.vector)
    }
}

private enum Rotation3DFloatCodingKeys: String, CodingKey {
    case vector
}
