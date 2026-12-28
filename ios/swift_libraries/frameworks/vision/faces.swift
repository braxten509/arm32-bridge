// A face in a picture, with the lines of its features.
//
// Used by programs that read faces. Our Vision finds none, so these are what a program makes itself.
// Uses our Vision's `VNFaceObservation`.
//
// Main parts, in order: the face, its capture quality, its landmarks, one region of landmarks.

import CoreGraphics
import CoreMedia
import Foundation

@objc private protocol FaceExtras {
    @objc(faceCaptureQuality) func quality() -> NSNumber?
}

@objc private protocol RegionExtras {
    @objc(normalizedPoints) func points() -> UnsafeRawPointer?
}

public struct FaceObservation: VisionObservation, BoundingBoxProviding {
    public var landmarks: FaceObservation.Landmarks2D?
    public let roll: Measurement<UnitAngle>
    public let yaw: Measurement<UnitAngle>
    public let pitch: Measurement<UnitAngle>
    public var captureQuality: FaceObservation.CaptureQuality?
    public var boundingBox: NormalizedRect
    let origin: ObservationOrigin

    public init(boundingBox: NormalizedRect, revision: DetectFaceRectanglesRequest.Revision? = nil) {
        self.boundingBox = boundingBox
        let level = Measurement(value: 0, unit: UnitAngle.radians)
        (roll, yaw, pitch) = (level, level, level)
        origin = ObservationOrigin(request: revision.map { .detectFaceRectanglesRequest($0) })
    }

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "FaceObservation \(boundingBox)" }

    public static func == (a: FaceObservation, b: FaceObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension FaceObservation {
    public struct CaptureQuality: Sendable, Hashable, Equatable, Codable, CustomStringConvertible {
        public let score: Float
        public let originatingRequestDescriptor: RequestDescriptor?

        public var description: String { return "CaptureQuality \(score)" }
    }
}

extension FaceObservation {
    public struct Landmarks2D: Codable, Equatable, Sendable, CustomStringConvertible, Hashable {
        let regions: [String: Region]
        public let originatingRequestDescriptor: RequestDescriptor?

        private func region(_ name: String) -> Region {
            return regions[name] ?? Region(
                pointsClassification: .disconnected, points: [], precisionEstimatesPerPoint: nil,
                originatingRequestDescriptor: originatingRequestDescriptor)
        }

        public var allPoints: FaceObservation.Landmarks2D.Region { return region("allPoints") }
        public var faceContour: FaceObservation.Landmarks2D.Region { return region("faceContour") }
        public var leftEye: FaceObservation.Landmarks2D.Region { return region("leftEye") }
        public var rightEye: FaceObservation.Landmarks2D.Region { return region("rightEye") }
        public var leftEyebrow: FaceObservation.Landmarks2D.Region { return region("leftEyebrow") }
        public var rightEyebrow: FaceObservation.Landmarks2D.Region { return region("rightEyebrow") }
        public var nose: FaceObservation.Landmarks2D.Region { return region("nose") }
        public var noseCrest: FaceObservation.Landmarks2D.Region { return region("noseCrest") }
        public var medianLine: FaceObservation.Landmarks2D.Region { return region("medianLine") }
        public var outerLips: FaceObservation.Landmarks2D.Region { return region("outerLips") }
        public var innerLips: FaceObservation.Landmarks2D.Region { return region("innerLips") }
        public var leftPupil: FaceObservation.Landmarks2D.Region { return region("leftPupil") }
        public var rightPupil: FaceObservation.Landmarks2D.Region { return region("rightPupil") }
        public var description: String { return "Landmarks2D \(regions.keys.sorted())" }
    }
}

extension FaceObservation.Landmarks2D {
    public struct Region: Codable, Equatable, Sendable, Hashable, CustomStringConvertible {
        public enum PointsClassification: Codable, Hashable, Sendable, Equatable {
            case closedPath
            case disconnected
            case openPath
        }

        public let pointsClassification: FaceObservation.Landmarks2D.Region.PointsClassification
        public let points: [NormalizedPoint]
        public let precisionEstimatesPerPoint: [Float]?
        public let originatingRequestDescriptor: RequestDescriptor?

        // The points are measured within the face; this gives them in the whole picture's pixels.
        public func pointsInImageCoordinates(
            _ imageSize: CGSize, origin: CoordinateOrigin = .lowerLeft
        ) -> [CGPoint] {
            return points.map { $0.toImageCoordinates(imageSize, origin: origin) }
        }

        public func hash(into hasher: inout Hasher) {
            hasher.combine(points)
        }

        public var description: String { return "Region of \(points.count) points" }
    }
}

extension FaceObservation: Codable {}

extension FaceObservation {
    public init(_ observation: VNFaceObservation) {
        boundingBox = NormalizedRect(normalizedRect: observation.boundingBox)
        func angle(_ number: NSNumber?) -> Measurement<UnitAngle> {
            return Measurement(value: number?.doubleValue ?? 0, unit: UnitAngle.radians)
        }
        roll = angle(observation.roll)
        yaw = angle(observation.yaw)
        pitch = angle(observation.pitch)
        origin = ObservationOrigin(observation, from: nil)
        let score = unsafeBitCast(observation, to: FaceExtras.self).quality()
        captureQuality = score.map {
            CaptureQuality(score: $0.floatValue, originatingRequestDescriptor: nil)
        }
        landmarks = observation.landmarks.map { found -> Landmarks2D in
            typealias Kind = Landmarks2D.Region.PointsClassification
            let parts: [(String, VNFaceLandmarkRegion2D?, Kind)] = [
                ("allPoints", found.allPoints, .disconnected), ("faceContour", found.faceContour, .openPath),
                ("leftEye", found.leftEye, .closedPath), ("rightEye", found.rightEye, .closedPath),
                ("leftEyebrow", found.leftEyebrow, .openPath),
                ("rightEyebrow", found.rightEyebrow, .openPath),
                ("nose", found.nose, .openPath), ("noseCrest", found.noseCrest, .openPath),
                ("medianLine", found.medianLine, .openPath), ("outerLips", found.outerLips, .closedPath),
                ("innerLips", found.innerLips, .closedPath), ("leftPupil", found.leftPupil, .disconnected),
                ("rightPupil", found.rightPupil, .disconnected),
            ]
            var regions: [String: Landmarks2D.Region] = [:]
            let box = observation.boundingBox
            for (name, part, kind) in parts {
                guard let part = part,
                      let start = unsafeBitCast(part, to: RegionExtras.self).points() else { continue }
                let raw = UnsafeBufferPointer(
                    start: start.assumingMemoryBound(to: CGPoint.self), count: Int(part.pointCount))
                let points = raw.map {
                    NormalizedPoint(x: box.origin.x + $0.x * box.width, y: box.origin.y + $0.y * box.height)
                }
                regions[name] = Landmarks2D.Region(
                    pointsClassification: kind, points: points, precisionEstimatesPerPoint: nil,
                    originatingRequestDescriptor: nil)
            }
            return Landmarks2D(regions: regions, originatingRequestDescriptor: nil)
        }
    }
}
