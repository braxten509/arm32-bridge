// Projective transforms kept as a matrix, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension ProjectiveTransform3DFloat {
    public var translation: Vector3DFloat {
        get {
            let last = matrix.columns.3
            return Vector3DFloat(x: last.x, y: last.y, z: last.z)
        }
        set { matrix.columns.3 = simd_float4(newValue.x, newValue.y, newValue.z, matrix.columns.3.w) }
    }

    public init() {
        self.init(numbers: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1])
    }

    public init(
        scale: Size3DFloat = Size3DFloat(width: 1.0, height: 1, depth: 1), rotation: Rotation3DFloat = .identity,
        translation: Vector3DFloat = .zero
    ) {
        let affine = AffineTransform3DFloat(scale: scale, rotation: rotation, translation: translation)
        self.init(numbers: spatialNumbers(spatialSquare(affine.matrix)))
    }

    public init(pose: Pose3DFloat) {
        self.init(numbers: spatialNumbers(pose.matrix))
    }

    public init(scaledPose: ScaledPose3DFloat) {
        self.init(numbers: spatialNumbers(scaledPose.matrix))
    }

    public func isApproximatelyEqual(
        to other: ProjectiveTransform3DFloat, tolerance: Float = sqrt(.ulpOfOne)
    ) -> Bool {
        zip(numbers, other.numbers).allSatisfy { Swift.abs($0 - $1) <= tolerance }
    }

    public func flipped(along axis: Axis3D) -> ProjectiveTransform3DFloat {
        let signs = spatialSigns(axis, like: simd_float3())
        return scaledBy(x: signs.x, y: signs.y, z: signs.z)
    }

    public mutating func flip(along axis: Axis3D) {
        self = flipped(along: axis)
    }

    public func scaledBy(x: Float, y: Float, z: Float) -> ProjectiveTransform3DFloat {
        concatenating(ProjectiveTransform3DFloat(
            scale: Size3DFloat(width: x, height: y, depth: z), rotation: Rotation3DFloat(),
            translation: Vector3DFloat(simd_float3())))
    }

    public func isUniform(overDimensions: Dimension3DSet) -> Bool {
        spatialUniform(matrix, overDimensions)
    }

    public init(shear: AxisWithFactorsFloat) {
        self.init(numbers: spatialNumbers(spatialSquare(AffineTransform3DFloat(shear: shear).matrix)))
    }

    public func sheared(_ shear: AxisWithFactorsFloat) -> ProjectiveTransform3DFloat {
        concatenating(ProjectiveTransform3DFloat(shear: shear))
    }

    public var rotation: Rotation3DFloat? {
        spatialTurn(matrix).map { Rotation3DFloat(quaternion: $0) }
    }

    public var inverse: ProjectiveTransform3DFloat? {
        guard simd_determinant(matrix) != 0 else { return nil }
        return ProjectiveTransform3DFloat(numbers: spatialNumbers(matrix.inverse))
    }

    public static func == (lhs: ProjectiveTransform3DFloat, rhs: ProjectiveTransform3DFloat) -> Bool {
        lhs.numbers == rhs.numbers
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: ProjectiveTransform3DFloatCodingKeys.self)
        try values.encode(numbers, forKey: .matrix)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: ProjectiveTransform3DFloatCodingKeys.self)
        let matrix = try values.decode([Float].self, forKey: .matrix)
        self.init(numbers: matrix)
    }

    public var description: String {
        "(matrix: \(matrix))"
    }

    public var customMirror: Mirror {
        Mirror(self, children: ["matrix": matrix], displayStyle: .struct)
    }

    public var scaleComponent: Size3DFloat {
        Size3DFloat(spatialScale(matrix) ?? simd_float3(repeating: .nan))
    }

    public init(_ matrix: simd_double4x4) {
        self.init(numbers: spatialNumbers(spatialNarrowed(matrix)))
    }

    public static func * (
        lhs: ProjectiveTransform3DFloat, rhs: ProjectiveTransform3DFloat
    ) -> ProjectiveTransform3DFloat {
        lhs.concatenating(rhs)
    }

    public static func *= (lhs: inout ProjectiveTransform3DFloat, rhs: ProjectiveTransform3DFloat) {
        lhs = lhs.concatenating(rhs)
    }

    public init(_ transform: ProjectiveTransform3D) {
        self.init(numbers: transform.numbers.map { Float($0) })
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(numbers)
    }
}

private enum ProjectiveTransform3DFloatCodingKeys: String, CodingKey {
    case matrix
}
