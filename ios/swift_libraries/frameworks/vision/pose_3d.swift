// A person's joints in space.
//
// Used by programs that read poses with depth. Our Vision finds none, so results come from stored ones.
// Uses the shared origin of all results.
//
// Main parts, in order: a joint in space, the pose, its names, its questions.

import CoreGraphics
import CoreMedia
import Foundation
import simd

// A matrix written as its four columns.
private struct Columns: Codable {
    let values: [SIMD4<Float>]

    init(_ matrix: simd_float4x4) {
        values = [matrix.columns.0, matrix.columns.1, matrix.columns.2, matrix.columns.3]
    }

    var matrix: simd_float4x4 {
        guard values.count == 4 else { return matrix_identity_float4x4 }
        return simd_float4x4(columns: (values[0], values[1], values[2], values[3]))
    }
}

public struct Joint3D: Codable, Equatable, Hashable, Sendable {
    public let position: simd_float4x4
    public let localPosition: simd_float4x4
    public let identifier: String
    public let parentJoint: String

    public init(position: simd_float4x4, localPosition: simd_float4x4, identifer: String, parentJoint: String) {
        (self.position, self.localPosition) = (position, localPosition)
        (identifier, self.parentJoint) = (identifer, parentJoint)
    }

    private enum CodingKeys: String, CodingKey {
        case position, localPosition, identifier, parentJoint
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        position = try values.decode(Columns.self, forKey: .position).matrix
        localPosition = try values.decode(Columns.self, forKey: .localPosition).matrix
        identifier = try values.decode(String.self, forKey: .identifier)
        parentJoint = try values.decode(String.self, forKey: .parentJoint)
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encode(Columns(position), forKey: .position)
        try values.encode(Columns(localPosition), forKey: .localPosition)
        try values.encode(identifier, forKey: .identifier)
        try values.encode(parentJoint, forKey: .parentJoint)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(identifier)
        hasher.combine(position.columns.3)
    }

    public static func == (a: Joint3D, b: Joint3D) -> Bool {
        return a.identifier == b.identifier && a.parentJoint == b.parentJoint && a.position == b.position
            && a.localPosition == b.localPosition
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}

public struct HumanBodyPose3DObservation: VisionObservation {
    public enum EstimationTechnique: Sendable, Equatable, Codable, Hashable {
        case reference
        case measured
    }

    public enum JointName: String, Hashable, Sendable, Codable {
        case topHead, centerHead, centerShoulder, leftShoulder, rightShoulder, leftElbow, rightElbow
        case leftWrist, rightWrist, leftHip, rightHip, leftKnee, rightKnee, leftAnkle, rightAnkle, root, spine

        // The joint this one hangs from; the root hangs from itself.
        var parent: JointName {
            switch self {
            case .root, .spine, .leftHip, .rightHip: return .root
            case .centerShoulder: return .spine
            case .centerHead, .leftShoulder, .rightShoulder: return .centerShoulder
            case .topHead: return .centerHead
            case .leftElbow: return .leftShoulder
            case .rightElbow: return .rightShoulder
            case .leftWrist: return .leftElbow
            case .rightWrist: return .rightElbow
            case .leftKnee: return .leftHip
            case .rightKnee: return .rightHip
            case .leftAnkle: return .leftKnee
            case .rightAnkle: return .rightKnee
            }
        }
    }

    public enum JointsGroupName: String, CaseIterable, Hashable, Sendable {
        case head, leftArm, leftLeg, rightArm, rightLeg, torso

        var members: [JointName] {
            switch self {
            case .head: return [.topHead, .centerHead]
            case .leftArm: return [.leftShoulder, .leftElbow, .leftWrist]
            case .leftLeg: return [.leftHip, .leftKnee, .leftAnkle]
            case .rightArm: return [.rightShoulder, .rightElbow, .rightWrist]
            case .rightLeg: return [.rightHip, .rightKnee, .rightAnkle]
            case .torso: return [.centerShoulder, .spine, .root]
            }
        }
    }

    private let joints: [String: Joint3D]
    private let camera: Columns
    public let heightEstimationTechnique: HumanBodyPose3DObservation.EstimationTechnique
    public let bodyHeight: Measurement<UnitLength>
    let origin: ObservationOrigin

    public var cameraOriginMatrix: simd_float4x4 { return camera.matrix }
    public var availableJointNames: [HumanBodyPose3DObservation.JointName] { return Array(allJoints().keys) }

    public var availableJointsGroupNames: [HumanBodyPose3DObservation.JointsGroupName] {
        return JointsGroupName.allCases.filter { !allJoints(in: $0).isEmpty }
    }

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "HumanBodyPose3DObservation \(joints.count) joints" }

    public func joint(for jointName: HumanBodyPose3DObservation.JointName) -> Joint3D? {
        return joints[jointName.rawValue]
    }

    public func allJoints(
        in groupName: HumanBodyPose3DObservation.JointsGroupName? = nil
    ) -> [HumanBodyPose3DObservation.JointName: Joint3D] {
        var found: [JointName: Joint3D] = [:]
        for (text, joint) in joints {
            guard let name = JointName(rawValue: text) else { continue }
            if groupName?.members.contains(name) ?? true { found[name] = joint }
        }
        return found
    }

    public func pointInImage(for jointName: HumanBodyPose3DObservation.JointName) -> NormalizedPoint {
        // Without the camera's lens no place in the picture is known.
        return .zero
    }

    public func parentJointName(
        for jointName: HumanBodyPose3DObservation.JointName
    ) -> HumanBodyPose3DObservation.JointName {
        return jointName.parent
    }

    public func cameraRelativePosition(
        for jointName: HumanBodyPose3DObservation.JointName
    ) -> simd_float4x4 {
        guard let joint = joint(for: jointName) else { return matrix_identity_float4x4 }
        return cameraOriginMatrix.inverse * joint.position
    }

    public static func == (a: HumanBodyPose3DObservation, b: HumanBodyPose3DObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension HumanBodyPose3DObservation {
    public init(_ observation: VNHumanBodyPose3DObservation) {
        joints = [:]
        camera = Columns(matrix_identity_float4x4)
        heightEstimationTechnique = .reference
        bodyHeight = Measurement(value: 1.8, unit: UnitLength.meters)
        origin = ObservationOrigin(observation, from: nil)
    }
}

extension HumanBodyPose3DObservation: Codable {}
