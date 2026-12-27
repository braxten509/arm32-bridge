// Affine transforms kept as a matrix
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension AffineTransform3D {
    public init?(projectiveTransform transform: ProjectiveTransform3D) {
        self.init(transform.matrix)
    }

    public init?(_ matrix: simd_double4x4) {
        // Only a last row of nothing but the final one leaves straight lines parallel.
        guard spatialIsAffine(matrix) else { return nil }
        self.init(lastRowDropped: matrix)
    }

    public init(translation: Size3D) {
        self.init(scale: Size3D(width: 1, height: 1, depth: 1), rotation: Rotation3D(), translation: translation)
    }

    public func translated(by size: Size3D) -> AffineTransform3D {
        concatenating(AffineTransform3D(translation: size))
    }

    public var offset: Vector3D {
        get { translation }
        set { translation = newValue }
    }

    public func inverted() -> AffineTransform3D? {
        inverse
    }

    public init(matrix: simd_float4x3) {
        let wide = simd_double4x3(
            spatialWidened(matrix.columns.0), spatialWidened(matrix.columns.1), spatialWidened(matrix.columns.2),
            spatialWidened(matrix.columns.3))
        self.init(numbers: spatialNumbers(wide))
    }

    public init?(matrix: simd_float4x4) {
        self.init(spatialWidened(matrix))
    }

    public init?(matrix: simd_double4x4) {
        self.init(matrix)
    }

    public init?(_ matrix: simd_float4x4) {
        self.init(spatialWidened(matrix))
    }

    public static func * (lhs: AffineTransform3D, rhs: AffineTransform3D) -> AffineTransform3D {
        lhs.concatenating(rhs)
    }

    public static func *= (lhs: inout AffineTransform3D, rhs: AffineTransform3D) {
        lhs = lhs.concatenating(rhs)
    }

    public init(_ matrix: simd_float4x3) {
        self.init(matrix: matrix)
    }

    public init(truncating matrix: simd_float4x4) {
        let wide = spatialWidened(matrix)
        self.init(lastRowDropped: wide)
    }

    public init(_ transform: AffineTransform3DFloat) {
        self.init(numbers: transform.numbers.map { Double($0) })
    }

    public var translation: Vector3D {
        get { Vector3D(matrix.columns.3) }
        set { matrix.columns.3 = newValue.vector }
    }

    public func isApproximatelyEqual(to other: AffineTransform3D, tolerance: Double = sqrt(.ulpOfOne)) -> Bool {
        zip(numbers, other.numbers).allSatisfy { Swift.abs($0 - $1) <= tolerance }
    }

    public init() {
        self.init(numbers: [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0])
    }

    public init(
        scale: Size3D = Size3D(width: 1.0, height: 1, depth: 1), rotation: Rotation3D = .zero,
        translation: Size3D
    ) {
        self.init(scale: scale, rotation: rotation, translation: Vector3D(translation))
    }

    public init(
        scale: Size3D = Size3D(width: 1.0, height: 1, depth: 1), rotation: Rotation3D = .zero,
        translation: Vector3D = .zero
    ) {
        let turn = simd_double3x3(rotation.quaternion)
        self.init(lastRowDropped: spatialSquare(simd_double4x3(
            turn.columns.0 * scale.width, turn.columns.1 * scale.height, turn.columns.2 * scale.depth,
            translation.vector)))
    }

    public init(shear: AxisWithFactors) {
        let part = spatialShear(shear)
        self.init(lastRowDropped: spatialSquare(
            simd_double4x3(part.columns.0, part.columns.1, part.columns.2, simd_double3())))
    }

    public init(pose: Pose3D) {
        self.init(lastRowDropped: pose.matrix)
    }

    public init(scaledPose: ScaledPose3D) {
        self.init(lastRowDropped: scaledPose.matrix)
    }

    public func sheared(_ shear: AxisWithFactors) -> AffineTransform3D {
        concatenating(AffineTransform3D(shear: shear))
    }

    public func scaledBy(x: Double = 1, y: Double = 1, z: Double = 1) -> AffineTransform3D {
        concatenating(AffineTransform3D(
            scale: Size3D(width: x, height: y, depth: z), rotation: Rotation3D(),
            translation: Vector3D(simd_double3())))
    }

    public func isUniform(overDimensions: Dimension3DSet) -> Bool {
        spatialUniform(spatialSquare(matrix), overDimensions)
    }

    public func flipped(along axis: Axis3D) -> AffineTransform3D {
        let signs = spatialSigns(axis, like: simd_double3())
        return scaledBy(x: signs.x, y: signs.y, z: signs.z)
    }

    public mutating func flip(along axis: Axis3D) {
        self = flipped(along: axis)
    }

    public var rotation: Rotation3D? {
        spatialTurn(spatialSquare(matrix)).map { Rotation3D(quaternion: $0) }
    }

    public var inverse: AffineTransform3D? {
        let square = spatialSquare(matrix)
        guard simd_determinant(square) != 0 else { return nil }
        return AffineTransform3D(lastRowDropped: square.inverse)
    }

    public static func == (lhs: AffineTransform3D, rhs: AffineTransform3D) -> Bool {
        lhs.numbers == rhs.numbers
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: AffineTransform3DCodingKeys.self)
        try values.encode(numbers, forKey: .matrix)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: AffineTransform3DCodingKeys.self)
        let matrix = try values.decode([Double].self, forKey: .matrix)
        self.init(numbers: matrix)
    }

    public func changeBasis(from: AffineTransform3D = .identity, to: AffineTransform3D) -> AffineTransform3D? {
        guard let undoFrom = from.inverse, let undoTo = to.inverse else { return nil }
        return undoTo.concatenating(from).concatenating(self).concatenating(undoFrom).concatenating(to)
    }

    public var description: String {
        "(matrix: \(matrix))"
    }

    public var customMirror: Mirror {
        Mirror(self, children: ["matrix": matrix], displayStyle: .struct)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(numbers)
    }
}

private enum AffineTransform3DCodingKeys: String, CodingKey {
    case matrix
}
