// Facts about the lenses that filmed a stereo video.
//
// Used by format descriptions and spatial video settings.
// Uses CoreFoundation dictionaries, keyed by the names media files carry.
//
// Main parts, in order: the collection and its named choices, one lens's calibration.

import Foundation
import simd
@_exported import CoreMedia

extension CMFormatDescription.Extensions.Value {
    public enum CameraCalibrationDataLensCollection: Sendable, RawRepresentable {
        public enum AlgorithmKind: Sendable, RawRepresentable {
            case parametric

            public var rawValue: CFString { "ParametricLens" as CFString }

            public init?(rawValue: CFString) {
                guard rawValue as String == "ParametricLens" else { return nil }
                self = .parametric
            }
        }

        public enum LensRole: Sendable, RawRepresentable {
            case mono
            case left
            case right

            public var rawValue: CFString {
                switch self {
                case .mono: return "Mono" as CFString
                case .left: return "Left" as CFString
                case .right: return "Right" as CFString
                }
            }

            public init?(rawValue: CFString) {
                switch rawValue as String {
                case "Mono": self = .mono
                case "Left": self = .left
                case "Right": self = .right
                default: return nil
                }
            }
        }

        public enum LensDomain: Sendable, RawRepresentable {
            case color

            public var rawValue: CFString { "Color" as CFString }

            public init?(rawValue: CFString) {
                guard rawValue as String == "Color" else { return nil }
                self = .color
            }
        }

        public enum ExtrinsicOriginSource: Sendable, RawRepresentable {
            case stereoCameraSystemBaseline

            public var rawValue: CFString { "StereoCameraSystemBaseline" as CFString }

            public init?(rawValue: CFString) {
                guard rawValue as String == "StereoCameraSystemBaseline" else { return nil }
                self = .stereoCameraSystemBaseline
            }
        }

        public struct Calibration: Sendable, RawRepresentable {
            public var algorithmKind: AlgorithmKind
            public var identifier: Int32
            public var domain: LensDomain
            public var role: LensRole
            public var distortionCoefficients: SIMD4<Float>
            public var xFrameAdjustmentsPolynomial: SIMD3<Float>
            public var yFrameAdjustmentsPolynomial: SIMD3<Float>
            public var radialAngleLimit: Float
            public var intrinsicMatrix: simd_float3x3
            public var intrinsicMatrixProjectionOffset: Float
            public var intrinsicMatrixReferenceDimensions: CGSize
            public var extrinsicOriginSource: ExtrinsicOriginSource
            public var extrinsicOrientationQuaternion: SIMD3<Float>

            public init(
                algorithmKind: AlgorithmKind, identifier: Int32, domain: LensDomain, role: LensRole,
                distortionCoefficients: SIMD4<Float>, xFrameAdjustmentsPolynomial: SIMD3<Float>,
                yFrameAdjustmentsPolynomial: SIMD3<Float>, radialAngleLimit: Float, intrinsicMatrix: simd_float3x3,
                intrinsicMatrixProjectionOffset: Float, intrinsicMatrixReferenceDimensions: CGSize,
                extrinsicOriginSource: ExtrinsicOriginSource, extrinsicOrientationQuaternion: SIMD3<Float>
            ) {
                self.algorithmKind = algorithmKind
                self.identifier = identifier
                self.domain = domain
                self.role = role
                self.distortionCoefficients = distortionCoefficients
                self.xFrameAdjustmentsPolynomial = xFrameAdjustmentsPolynomial
                self.yFrameAdjustmentsPolynomial = yFrameAdjustmentsPolynomial
                self.radialAngleLimit = radialAngleLimit
                self.intrinsicMatrix = intrinsicMatrix
                self.intrinsicMatrixProjectionOffset = intrinsicMatrixProjectionOffset
                self.intrinsicMatrixReferenceDimensions = intrinsicMatrixReferenceDimensions
                self.extrinsicOriginSource = extrinsicOriginSource
                self.extrinsicOrientationQuaternion = extrinsicOrientationQuaternion
            }

            public var rawValue: CFDictionary {
                let columns = [intrinsicMatrix.columns.0, intrinsicMatrix.columns.1, intrinsicMatrix.columns.2]
                let size = intrinsicMatrixReferenceDimensions
                return [
                    "LensAlgorithmKind": algorithmKind.rawValue,
                    "LensIdentifier": identifier,
                    "LensDomain": domain.rawValue,
                    "LensRole": role.rawValue,
                    "LensDistortions": (0..<4).map { distortionCoefficients[$0] },
                    "LensFrameAdjustmentsPolynomialX": (0..<3).map { xFrameAdjustmentsPolynomial[$0] },
                    "LensFrameAdjustmentsPolynomialY": (0..<3).map { yFrameAdjustmentsPolynomial[$0] },
                    "RadialAngleLimit": radialAngleLimit,
                    "IntrinsicMatrix": columns.flatMap { [$0.x, $0.y, $0.z] },
                    "IntrinsicMatrixProjectionOffset": intrinsicMatrixProjectionOffset,
                    "IntrinsicMatrixReferenceDimensions": [Double(size.width), Double(size.height)],
                    "ExtrinsicOriginSource": extrinsicOriginSource.rawValue,
                    "ExtrinsicOrientationQuaternion": (0..<3).map { extrinsicOrientationQuaternion[$0] },
                ] as NSDictionary as CFDictionary
            }

            public init?(rawValue: CFDictionary) {
                let entries = rawValue as NSDictionary
                func numbers(_ key: String, _ count: Int) -> [Float]? {
                    let list = (entries[key] as? [NSNumber])?.map { $0.floatValue }
                    return list?.count == count ? list : nil
                }
                func name(_ key: String) -> CFString? { (entries[key] as? String).map { $0 as CFString } }
                guard
                    let algorithm = name("LensAlgorithmKind").flatMap(AlgorithmKind.init(rawValue:)),
                    let identifier = (entries["LensIdentifier"] as? NSNumber)?.int32Value,
                    let domain = name("LensDomain").flatMap(LensDomain.init(rawValue:)),
                    let role = name("LensRole").flatMap(LensRole.init(rawValue:)),
                    let distortion = numbers("LensDistortions", 4),
                    let adjustX = numbers("LensFrameAdjustmentsPolynomialX", 3),
                    let adjustY = numbers("LensFrameAdjustmentsPolynomialY", 3),
                    let matrix = numbers("IntrinsicMatrix", 9),
                    let size = numbers("IntrinsicMatrixReferenceDimensions", 2),
                    let origin = name("ExtrinsicOriginSource").flatMap(ExtrinsicOriginSource.init(rawValue:)),
                    let turn = numbers("ExtrinsicOrientationQuaternion", 3)
                else { return nil }
                self.init(
                    algorithmKind: algorithm, identifier: identifier, domain: domain, role: role,
                    distortionCoefficients: SIMD4(distortion[0], distortion[1], distortion[2], distortion[3]),
                    xFrameAdjustmentsPolynomial: SIMD3(adjustX[0], adjustX[1], adjustX[2]),
                    yFrameAdjustmentsPolynomial: SIMD3(adjustY[0], adjustY[1], adjustY[2]),
                    radialAngleLimit: (entries["RadialAngleLimit"] as? NSNumber)?.floatValue ?? 0,
                    intrinsicMatrix: simd_float3x3(
                        SIMD3(matrix[0], matrix[1], matrix[2]), SIMD3(matrix[3], matrix[4], matrix[5]),
                        SIMD3(matrix[6], matrix[7], matrix[8])),
                    intrinsicMatrixProjectionOffset:
                        (entries["IntrinsicMatrixProjectionOffset"] as? NSNumber)?.floatValue ?? 0,
                    intrinsicMatrixReferenceDimensions: CGSize(width: Double(size[0]), height: Double(size[1])),
                    extrinsicOriginSource: origin, extrinsicOrientationQuaternion: SIMD3(turn[0], turn[1], turn[2]))
            }
        }

        case mono(Calibration)
        case stereo(left: Calibration, right: Calibration)

        public var rawValue: CFArray {
            switch self {
            case .mono(let lens): return [lens.rawValue] as NSArray as CFArray
            case .stereo(let left, let right): return [left.rawValue, right.rawValue] as NSArray as CFArray
            }
        }

        public init?(rawValue: CFArray) {
            let list = rawValue as NSArray as? [NSDictionary] ?? []
            let lenses = list.compactMap { Calibration(rawValue: $0 as CFDictionary) }
            guard lenses.count == list.count else { return nil }
            switch lenses.count {
            case 1: self = .mono(lenses[0])
            case 2: self = .stereo(left: lenses[0], right: lenses[1])
            default: return nil
            }
        }
    }

    public static func cameraCalibrationDataLensCollection(
        _ value: CameraCalibrationDataLensCollection
    ) -> CMFormatDescription.Extensions.Value {
        CMFormatDescription.Extensions.Value(value.rawValue)
    }
}
