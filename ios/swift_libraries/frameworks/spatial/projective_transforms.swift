// Projective transforms kept as a matrix
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension ProjectiveTransform3D {
    public init(translation: Size3D) {
        self.init(scale: Size3D(width: 1, height: 1, depth: 1), rotation: Rotation3D(), translation: translation)
    }

    public func translated(by size: Size3D) -> ProjectiveTransform3D {
        concatenating(ProjectiveTransform3D(translation: size))
    }

    public var offset: Vector3D {
        get { translation }
        set { translation = newValue }
    }

    public func inverted() -> ProjectiveTransform3D? {
        inverse
    }

    public init(matrix: simd_float4x4) {
        self.init(numbers: spatialNumbers(spatialWidened(matrix)))
    }

    public static func * (lhs: ProjectiveTransform3D, rhs: ProjectiveTransform3D) -> ProjectiveTransform3D {
        lhs.concatenating(rhs)
    }

    public static func *= (lhs: inout ProjectiveTransform3D, rhs: ProjectiveTransform3D) {
        lhs = lhs.concatenating(rhs)
    }

    public var translation: Vector3D {
        get {
            let last = matrix.columns.3
            return Vector3D(x: last.x, y: last.y, z: last.z)
        }
        set { matrix.columns.3 = simd_double4(newValue.x, newValue.y, newValue.z, matrix.columns.3.w) }
    }

    public init() {
        self.init(numbers: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1])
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
        let affine = AffineTransform3D(scale: scale, rotation: rotation, translation: translation)
        self.init(numbers: spatialNumbers(spatialSquare(affine.matrix)))
    }

    public init(pose: Pose3D) {
        self.init(numbers: spatialNumbers(pose.matrix))
    }

    public init(scaledPose: ScaledPose3D) {
        self.init(numbers: spatialNumbers(scaledPose.matrix))
    }

    public func isApproximatelyEqual(to other: ProjectiveTransform3D, tolerance: Double = sqrt(.ulpOfOne)) -> Bool {
        zip(numbers, other.numbers).allSatisfy { Swift.abs($0 - $1) <= tolerance }
    }

    public func flipped(along axis: Axis3D) -> ProjectiveTransform3D {
        let signs = spatialSigns(axis, like: simd_double3())
        return scaledBy(x: signs.x, y: signs.y, z: signs.z)
    }

    public mutating func flip(along axis: Axis3D) {
        self = flipped(along: axis)
    }

    public func scaledBy(x: Double, y: Double, z: Double) -> ProjectiveTransform3D {
        concatenating(ProjectiveTransform3D(
            scale: Size3D(width: x, height: y, depth: z), rotation: Rotation3D(),
            translation: Vector3D(simd_double3())))
    }

    public func isUniform(overDimensions: Dimension3DSet) -> Bool {
        spatialUniform(matrix, overDimensions)
    }

    public init(shear: AxisWithFactors) {
        self.init(numbers: spatialNumbers(spatialSquare(AffineTransform3D(shear: shear).matrix)))
    }

    public func sheared(_ shear: AxisWithFactors) -> ProjectiveTransform3D {
        concatenating(ProjectiveTransform3D(shear: shear))
    }

    public var rotation: Rotation3D? {
        spatialTurn(matrix).map { Rotation3D(quaternion: $0) }
    }

    public var scale: Size3D? {
        spatialScale(matrix).map { Size3D($0) }
    }

    public var inverse: ProjectiveTransform3D? {
        guard simd_determinant(matrix) != 0 else { return nil }
        return ProjectiveTransform3D(numbers: spatialNumbers(matrix.inverse))
    }

    public static func == (lhs: ProjectiveTransform3D, rhs: ProjectiveTransform3D) -> Bool {
        lhs.numbers == rhs.numbers
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: ProjectiveTransform3DCodingKeys.self)
        try values.encode(numbers, forKey: .matrix)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: ProjectiveTransform3DCodingKeys.self)
        let matrix = try values.decode([Double].self, forKey: .matrix)
        self.init(numbers: matrix)
    }

    public var description: String {
        "(matrix: \(matrix))"
    }

    public var customMirror: Mirror {
        Mirror(self, children: ["matrix": matrix], displayStyle: .struct)
    }

    public var scaleComponent: Size3D {
        Size3D(spatialScale(matrix) ?? simd_double3(repeating: .nan))
    }

    public init(_ matrix: simd_float4x4) {
        self.init(matrix: matrix)
    }

    public init(_ transform: ProjectiveTransform3DFloat) {
        self.init(numbers: transform.numbers.map { Double($0) })
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(numbers)
    }
}

private enum ProjectiveTransform3DCodingKeys: String, CodingKey {
    case matrix
}
