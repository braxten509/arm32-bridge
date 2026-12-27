// Places given by a distance and two angles, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension SphericalCoordinates3DFloat {
    public init(x: Float, y: Float, z: Float) {
        self.init()
        let length = (x * x + y * y + z * z).squareRoot()
        radius = length
        inclination = Angle2DFloat(radians: length == 0 ? 0 : Foundation.acos(y / length))
        azimuth = Angle2DFloat(radians: Foundation.atan2(x, z))
    }

    public init(_ vector: simd_float3) {
        self.init(x: vector.x, y: vector.y, z: vector.z)
    }

    public init(_ point: Point3DFloat) {
        self.init(x: point.x, y: point.y, z: point.z)
    }

    public init(_ vector: Vector3DFloat) {
        self.init(x: vector.x, y: vector.y, z: vector.z)
    }

    public static func == (lhs: SphericalCoordinates3DFloat, rhs: SphericalCoordinates3DFloat) -> Bool {
        return lhs.radius == rhs.radius && lhs.inclination == rhs.inclination && lhs.azimuth == rhs.azimuth
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: SphericalCoordinates3DFloatCodingKeys.self)
        try values.encode(radius, forKey: .radius)
        try values.encode(inclination, forKey: .inclination)
        try values.encode(azimuth, forKey: .azimuth)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: SphericalCoordinates3DFloatCodingKeys.self)
        let radius = try values.decode(Float.self, forKey: .radius)
        let inclination = try values.decode(Angle2DFloat.self, forKey: .inclination)
        let azimuth = try values.decode(Angle2DFloat.self, forKey: .azimuth)
        self.init()
                self.radius = radius
                self.inclination = inclination
                self.azimuth = azimuth
    }

    public var description: String {
        "(radius: \(radius), inclination: \(inclination), azimuth: \(azimuth))"
    }

    public var customMirror: Mirror {
        return Mirror(
            self, children: ["radius": radius, "inclination": inclination, "azimuth": azimuth],
            displayStyle: .struct)
    }

    public init(_ source: simd_packed_float4) {
        self.init(x: source.x, y: source.y, z: source.z)
    }

    public init(_ coords: SphericalCoordinates3D) {
        self.init()
        radius = Float(coords.radius)
        inclination = Angle2DFloat(coords.inclination)
        azimuth = Angle2DFloat(coords.azimuth)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(radius)
        hasher.combine(inclination)
        hasher.combine(azimuth)
    }
}

private enum SphericalCoordinates3DFloatCodingKeys: String, CodingKey {
    case radius, inclination, azimuth
}
