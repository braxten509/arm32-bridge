// Affine transforms kept as a matrix, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension AffineTransform3DFloat {
    public init(_ matrix: simd_double4x3) {
        self.init(numbers: spatialNumbers(matrix).map { Float($0) })
    }

    public init(truncating matrix: simd_double4x4) {
        self.init(lastRowDropped: spatialNarrowed(matrix))
    }

    public static func * (lhs: AffineTransform3DFloat, rhs: AffineTransform3DFloat) -> AffineTransform3DFloat {
        lhs.concatenating(rhs)
    }

    public static func *= (lhs: inout AffineTransform3DFloat, rhs: AffineTransform3DFloat) {
        lhs = lhs.concatenating(rhs)
    }

    public var translation: Vector3DFloat {
        get { Vector3DFloat(matrix.columns.3) }
        set { matrix.columns.3 = newValue.vector }
    }

    public func isApproximatelyEqual(to other: AffineTransform3DFloat, tolerance: Float = sqrt(.ulpOfOne)) -> Bool {
        zip(numbers, other.numbers).allSatisfy { Swift.abs($0 - $1) <= tolerance }
    }

    public init() {
        self.init(numbers: [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0])
    }

    public init(
        scale: Size3DFloat = Size3DFloat(width: 1.0, height: 1, depth: 1), rotation: Rotation3DFloat = .identity,
        translation: Vector3DFloat = .zero
    ) {
        let turn = simd_float3x3(rotation.quaternion)
        self.init(lastRowDropped: spatialSquare(simd_float4x3(
            turn.columns.0 * scale.width, turn.columns.1 * scale.height, turn.columns.2 * scale.depth,
            translation.vector)))
    }

    public init(shear: AxisWithFactorsFloat) {
        let part = spatialShear(shear)
        self.init(lastRowDropped: spatialSquare(
            simd_float4x3(part.columns.0, part.columns.1, part.columns.2, simd_float3())))
    }

    public init(pose: Pose3DFloat) {
        self.init(lastRowDropped: pose.matrix)
    }

    public init(scaledPose: ScaledPose3DFloat) {
        self.init(lastRowDropped: scaledPose.matrix)
    }

    public func sheared(_ shear: AxisWithFactorsFloat) -> AffineTransform3DFloat {
        concatenating(AffineTransform3DFloat(shear: shear))
    }

    public func scaledBy(x: Float = 1, y: Float = 1, z: Float = 1) -> AffineTransform3DFloat {
        concatenating(AffineTransform3DFloat(
            scale: Size3DFloat(width: x, height: y, depth: z), rotation: Rotation3DFloat(),
            translation: Vector3DFloat(simd_float3())))
    }

    public func isUniform(overDimensions: Dimension3DSet) -> Bool {
        spatialUniform(spatialSquare(matrix), overDimensions)
    }

    public func flipped(along axis: Axis3D) -> AffineTransform3DFloat {
        let signs = spatialSigns(axis, like: simd_float3())
        return scaledBy(x: signs.x, y: signs.y, z: signs.z)
    }

    public mutating func flip(along axis: Axis3D) {
        self = flipped(along: axis)
    }

    public var rotation: Rotation3DFloat? {
        spatialTurn(spatialSquare(matrix)).map { Rotation3DFloat(quaternion: $0) }
    }

    public var inverse: AffineTransform3DFloat? {
        let square = spatialSquare(matrix)
        guard simd_determinant(square) != 0 else { return nil }
        return AffineTransform3DFloat(lastRowDropped: square.inverse)
    }

    public func changeBasis(
        from: AffineTransform3DFloat = .identity, to: AffineTransform3DFloat
    ) -> AffineTransform3DFloat? {
        guard let undoFrom = from.inverse, let undoTo = to.inverse else { return nil }
        return undoTo.concatenating(from).concatenating(self).concatenating(undoFrom).concatenating(to)
    }

    public static func == (lhs: AffineTransform3DFloat, rhs: AffineTransform3DFloat) -> Bool {
        lhs.numbers == rhs.numbers
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: AffineTransform3DFloatCodingKeys.self)
        try values.encode(numbers, forKey: .matrix)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: AffineTransform3DFloatCodingKeys.self)
        let matrix = try values.decode([Float].self, forKey: .matrix)
        self.init(numbers: matrix)
    }

    public var description: String {
        "(matrix: \(matrix))"
    }

    public var customMirror: Mirror {
        Mirror(self, children: ["matrix": matrix], displayStyle: .struct)
    }

    public var columns: (Vector3DFloat, Vector3DFloat, Vector3DFloat, Vector3DFloat) {
        (Vector3DFloat(matrix.columns.0), Vector3DFloat(matrix.columns.1),
            Vector3DFloat(matrix.columns.2), Vector3DFloat(matrix.columns.3))
    }

    public init(_ transform: AffineTransform3D) {
        self.init(numbers: transform.numbers.map { Float($0) })
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(numbers)
    }
}

private enum AffineTransform3DFloatCodingKeys: String, CodingKey {
    case matrix
}
