// Rotations kept as quaternions
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Rotation3D {
    public init(axis: RotationAxis3D, angle: Angle2D) {
        let length = simd_length(axis.vector)
        if length == 0 {
            self.init()
        } else {
            self.init(quaternion: simd_quatd(angle: angle.radians, axis: axis.vector / length))
        }
    }

    public init(quaternion: simd_quatf) {
        self.init(quaternion: simd_quatd(
            ix: Double(quaternion.imag.x), iy: Double(quaternion.imag.y), iz: Double(quaternion.imag.z),
            r: Double(quaternion.real)))
    }

    public init(quaternion: simd_quatd) {
        // The value is exactly one quaternion; the plain memberwise form has this same name.
        self = unsafeBitCast(quaternion, to: Rotation3D.self)
    }

    public init(eye: Point3D, target: Point3D, up: Vector3D = Vector3D(x: 0, y: 1, z: 0)) {
        self.init(quaternion: spatialLook(forward: target.vector - eye.vector, up: up.vector))
    }

    public func applying(_ transform: ProjectiveTransform3D) -> Rotation3D {
        guard let turn = transform.rotation else { return self }
        return Rotation3D(quaternion: turn.quaternion * quaternion)
    }

    public static func * (lhs: Rotation3D, rhs: Double) -> Rotation3D {
        let path: Rotation3D.SlerpPath = lhs.quaternion.real >= 0 ? .shortest : .longest
        return Rotation3D.slerp(from: Rotation3D(), to: lhs, t: rhs, along: path)
    }

    public static func * (lhs: Double, rhs: Rotation3D) -> Rotation3D {
        rhs * lhs
    }

    public static func * (lhs: Rotation3D, rhs: Rotation3D) -> Rotation3D {
        Rotation3D(quaternion: lhs.quaternion * rhs.quaternion)
    }

    public static func *= (lhs: inout Rotation3D, rhs: Rotation3D) {
        lhs = lhs * rhs
    }

    public init(_ source: simd_packed_double4) {
        self.init(quaternion: simd_quatd(ix: source.x, iy: source.y, iz: source.z, r: source.w))
    }

    public init(_ quaternion: simd_quatf) {
        self.init(quaternion: quaternion)
    }

    public init(_ quaternion: simd_quatd) {
        self.init(quaternion: quaternion)
    }

    public var angle: Angle2D {
        get {
            let turn = quaternion.vector
            let sine = simd_length(simd_double3(turn.x, turn.y, turn.z))
            return Angle2D(radians: 2 * Foundation.atan2(sine, turn.w))
        }
        set { self = Rotation3D(axis: axis, angle: newValue) }
    }

    public var axis: RotationAxis3D {
        get {
            let turn = quaternion.vector
            let part = simd_double3(turn.x, turn.y, turn.z)
            let length = simd_length(part)
            return RotationAxis3D(length == 0 ? simd_double3() : part / length)
        }
        set { self = Rotation3D(axis: newValue, angle: angle) }
    }

    public init(
        position: Point3D = Point3D(x: 0, y: 0, z: 0), target: Point3D, up: Vector3D = Vector3D(x: 0, y: 1, z: 0)
    ) {
        self.init(quaternion: spatialLook(forward: target.vector - position.vector, up: up.vector))
    }

    public init(forward: Vector3D) {
        self.init(quaternion: spatialLook(forward: forward.vector, up: simd_double3(0, 1, 0)))
    }

    public init() {
        self.init(quaternion: simd_quatd(ix: 0, iy: 0, iz: 0, r: 1))
    }

    public func rotated(by rotation: Rotation3D) -> Rotation3D {
        Rotation3D(quaternion: rotation.quaternion * quaternion)
    }

    public func rotated(by quaternion: simd_quatd) -> Rotation3D {
        Rotation3D(quaternion: quaternion * self.quaternion)
    }

    public static func slerp(
        from: Rotation3D, to: Rotation3D, t: Double, along path: Rotation3D.SlerpPath = .shortest
    ) -> Rotation3D {
        let turn = path == .longest
            ? simd_slerp_longest(from.quaternion, to.quaternion, t)
            : simd_slerp(from.quaternion, to.quaternion, t)
        return Rotation3D(quaternion: turn)
    }

    public static func spline(
        leftEndpoint r0: Rotation3D, from r1: Rotation3D, to r2: Rotation3D, rightEndpoint r3: Rotation3D,
        t: Double
    ) -> Rotation3D {
        Rotation3D(quaternion: simd_spline(r0.quaternion, r1.quaternion, r2.quaternion, r3.quaternion, t))
    }

    public static func == (lhs: Rotation3D, rhs: Rotation3D) -> Bool {
        lhs.quaternion.vector == rhs.quaternion.vector
    }

    public func isApproximatelyEqual(to other: Rotation3D, tolerance: Double = sqrt(.ulpOfOne)) -> Bool {
        let first = quaternion.vector
        let second = other.quaternion.vector
        // A quaternion and its negation turn things the same way.
        let apart = simd_reduce_max(simd_abs(first - second))
        let mirrored = simd_reduce_max(simd_abs(first + second))
        return Swift.min(apart, mirrored) <= tolerance
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: Rotation3DCodingKeys.self)
        try values.encode(quaternion.vector, forKey: .vector)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: Rotation3DCodingKeys.self)
        let vector = try values.decode(SIMD4<Double>.self, forKey: .vector)
        self.init(simd_quatd(vector: vector))
    }

    public var description: String {
        "(vector: \(quaternion.vector))"
    }

    public var customMirror: Mirror {
        Mirror(self, children: ["vector": quaternion.vector], displayStyle: .struct)
    }

    public func swingTwist(twistAxis: RotationAxis3D) -> (swing: Rotation3D, twist: Rotation3D) {
        let turn = quaternion.vector
        let length = simd_length(twistAxis.vector)
        let unit = length == 0 ? simd_double3() : twistAxis.vector / length
        let along = unit * simd_dot(simd_double3(turn.x, turn.y, turn.z), unit)
        let size = (simd_length_squared(along) + turn.w * turn.w).squareRoot()
        let twist = size == 0 ? Rotation3D() : Rotation3D(quaternion: simd_quatd(
            ix: along.x / size, iy: along.y / size, iz: along.z / size, r: turn.w / size))
        return (Rotation3D(quaternion: quaternion * twist.quaternion.inverse), twist)
    }

    public init(_ rotation: Rotation3DFloat) {
        self.init(quaternion: rotation.quaternion)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(quaternion.vector)
    }
}

private enum Rotation3DCodingKeys: String, CodingKey {
    case vector
}
