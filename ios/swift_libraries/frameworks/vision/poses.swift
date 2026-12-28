// The joints of a person, a hand or an animal.
//
// Used by programs that read poses. Our Vision finds none, so results here come from stored ones.
// Uses the shared origin of all results.
//
// Main parts, in order: a joint, the body's pose, the hand's, the animal's.

import CoreGraphics
import CoreML
import CoreMedia
import Foundation

public struct Joint: Codable, Equatable, Hashable, Sendable, CustomStringConvertible {
    public let location: NormalizedPoint
    public let jointName: String
    public let confidence: Float

    public func distance(to joint: Joint) -> CGFloat {
        return hypot(location.x - joint.location.x, location.y - joint.location.y)
    }

    public var description: String { return "\(jointName) \(location) \(confidence)" }
}

public struct HumanBodyPoseObservation: VisionObservation, PoseProviding {
    public typealias PoseJointName = HumanBodyPoseObservation.JointName
    public typealias PoseJointsGroupName = HumanBodyPoseObservation.JointsGroupName

    public enum JointName: String, Hashable, Sendable, Codable {
        case leftEar, leftEye, rightEar, rightEye, neck, nose
        case leftShoulder, leftElbow, leftWrist, rightShoulder, rightElbow, rightWrist
        case root, leftHip, leftKnee, leftAnkle, rightHip, rightKnee, rightAnkle
    }

    public enum JointsGroupName: String, CaseIterable, Hashable, Sendable {
        case face, torso, leftArm, rightArm, leftLeg, rightLeg

        var members: [JointName] {
            switch self {
            case .face: return [.nose, .leftEye, .rightEye, .leftEar, .rightEar]
            case .torso: return [.neck, .leftShoulder, .rightShoulder, .root, .leftHip, .rightHip]
            case .leftArm: return [.leftShoulder, .leftElbow, .leftWrist]
            case .rightArm: return [.rightShoulder, .rightElbow, .rightWrist]
            case .leftLeg: return [.leftHip, .leftKnee, .leftAnkle]
            case .rightLeg: return [.rightHip, .rightKnee, .rightAnkle]
            }
        }
    }

    private let joints: [String: Joint]
    public let leftHand: HumanHandPoseObservation?
    public let rightHand: HumanHandPoseObservation?
    let origin: ObservationOrigin

    public func joint(for jointName: HumanBodyPoseObservation.JointName) -> Joint? {
        return joints[jointName.rawValue]
    }

    public func allJoints(
        in groupName: HumanBodyPoseObservation.JointsGroupName? = nil
    ) -> [HumanBodyPoseObservation.JointName: Joint] {
        var found: [JointName: Joint] = [:]
        for (text, joint) in joints {
            guard let name = JointName(rawValue: text) else { continue }
            if groupName?.members.contains(name) ?? true { found[name] = joint }
        }
        return found
    }

    public var availableJointNames: [HumanBodyPoseObservation.JointName] { return Array(allJoints().keys) }

    public var availableJointsGroupNames: [HumanBodyPoseObservation.JointsGroupName] {
        return JointsGroupName.allCases.filter { !allJoints(in: $0).isEmpty }
    }

    public var keypoints: MLMultiArray {
        get throws { throw VisionError.dataUnavailable("no model made these joints") }
    }

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "HumanBodyPoseObservation \(joints.count) joints" }

    public static func == (a: HumanBodyPoseObservation, b: HumanBodyPoseObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension HumanBodyPoseObservation: Codable {}

extension HumanBodyPoseObservation {
    // Our Vision finds no people, so a result of its kind holds no joints.
    public init(_ observation: VNHumanBodyPoseObservation) {
        (joints, leftHand, rightHand) = ([:], nil, nil)
        origin = ObservationOrigin(observation, from: nil)
    }
}

public struct HumanHandPoseObservation: VisionObservation, PoseProviding {
    public typealias PoseJointName = HumanHandPoseObservation.JointName
    public typealias PoseJointsGroupName = HumanHandPoseObservation.JointsGroupName

    public enum Chirality: Codable, Equatable, Hashable, Sendable {
        case left
        case right
    }

    public enum JointName: String, Hashable, Sendable, Codable {
        case thumbTip, thumbIP, thumbMP, thumbCMC
        case indexTip, indexDIP, indexPIP, indexMCP
        case middleTip, middleDIP, middlePIP, middleMCP
        case ringTip, ringDIP, ringPIP, ringMCP
        case littleTip, littleDIP, littlePIP, littleMCP
        case wrist
    }

    public enum JointsGroupName: String, CaseIterable, Hashable, Sendable {
        case thumb, indexFinger, littleFinger, middleFinger, ringFinger

        var members: [JointName] {
            switch self {
            case .thumb: return [.thumbTip, .thumbIP, .thumbMP, .thumbCMC]
            case .indexFinger: return [.indexTip, .indexDIP, .indexPIP, .indexMCP]
            case .littleFinger: return [.littleTip, .littleDIP, .littlePIP, .littleMCP]
            case .middleFinger: return [.middleTip, .middleDIP, .middlePIP, .middleMCP]
            case .ringFinger: return [.ringTip, .ringDIP, .ringPIP, .ringMCP]
            }
        }
    }

    private let joints: [String: Joint]
    public let chirality: HumanHandPoseObservation.Chirality?
    let origin: ObservationOrigin

    public func joint(for jointName: HumanHandPoseObservation.JointName) -> Joint? {
        return joints[jointName.rawValue]
    }

    public func allJoints(
        in groupName: HumanHandPoseObservation.JointsGroupName? = nil
    ) -> [HumanHandPoseObservation.PoseJointName: Joint] {
        var found: [JointName: Joint] = [:]
        for (text, joint) in joints {
            guard let name = JointName(rawValue: text) else { continue }
            if groupName?.members.contains(name) ?? true { found[name] = joint }
        }
        return found
    }

    public var availableJointNames: [HumanHandPoseObservation.JointName] { return Array(allJoints().keys) }

    public var availableJointsGroupNames: [HumanHandPoseObservation.JointsGroupName] {
        return JointsGroupName.allCases.filter { !allJoints(in: $0).isEmpty }
    }

    public var keypoints: MLMultiArray {
        get throws { throw VisionError.dataUnavailable("no model made these joints") }
    }

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "HumanHandPoseObservation \(joints.count) joints" }

    public static func == (a: HumanHandPoseObservation, b: HumanHandPoseObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension HumanHandPoseObservation: Codable {}

extension HumanHandPoseObservation {
    public init(_ observation: VNHumanHandPoseObservation) {
        (joints, chirality) = ([:], nil)
        origin = ObservationOrigin(observation, from: nil)
    }
}

public struct AnimalBodyPoseObservation: VisionObservation, PoseProviding {
    public typealias PoseJointName = AnimalBodyPoseObservation.JointName
    public typealias PoseJointsGroupName = AnimalBodyPoseObservation.JointsGroupName

    public enum JointName: String, Hashable, Sendable, Codable {
        case leftEarTop, leftEarMiddle, leftEarBottom, leftEye, neck, nose, rightEye
        case rightEarTop, rightEarMiddle, rightEarBottom
        case leftBackElbow, leftFrontElbow, rightFrontElbow, rightBackElbow
        case leftBackKnee, leftFrontKnee, rightBackKnee, rightFrontKnee
        case leftBackPaw, leftFrontPaw, rightBackPaw, rightFrontPaw
        case tailTop, tailMiddle, tailBottom
    }

    public enum JointsGroupName: String, CaseIterable, Hashable, Sendable {
        case forelegs, head, hindlegs, tail, trunk

        var members: [JointName] {
            switch self {
            case .forelegs:
                return [.leftFrontElbow, .rightFrontElbow, .leftFrontKnee, .rightFrontKnee,
                        .leftFrontPaw, .rightFrontPaw]
            case .head:
                return [.leftEarTop, .leftEarMiddle, .leftEarBottom, .rightEarTop, .rightEarMiddle,
                        .rightEarBottom, .leftEye, .rightEye, .nose]
            case .hindlegs:
                return [.leftBackElbow, .rightBackElbow, .leftBackKnee, .rightBackKnee,
                        .leftBackPaw, .rightBackPaw]
            case .tail: return [.tailTop, .tailMiddle, .tailBottom]
            case .trunk: return [.neck]
            }
        }
    }

    private let joints: [String: Joint]
    let origin: ObservationOrigin

    public func joint(for jointName: AnimalBodyPoseObservation.JointName) -> Joint? {
        return joints[jointName.rawValue]
    }

    public func allJoints(
        in groupName: AnimalBodyPoseObservation.JointsGroupName? = nil
    ) -> [AnimalBodyPoseObservation.JointName: Joint] {
        var found: [JointName: Joint] = [:]
        for (text, joint) in joints {
            guard let name = JointName(rawValue: text) else { continue }
            if groupName?.members.contains(name) ?? true { found[name] = joint }
        }
        return found
    }

    public var availableJointNames: [AnimalBodyPoseObservation.JointName] { return Array(allJoints().keys) }

    public var availableJointsGroupNames: [AnimalBodyPoseObservation.JointsGroupName] {
        return JointsGroupName.allCases.filter { !allJoints(in: $0).isEmpty }
    }

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "AnimalBodyPoseObservation \(joints.count) joints" }

    public static func == (a: AnimalBodyPoseObservation, b: AnimalBodyPoseObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension AnimalBodyPoseObservation: Codable {}

extension AnimalBodyPoseObservation {
    public init(_ observation: VNAnimalBodyPoseObservation) {
        joints = [:]
        origin = ObservationOrigin(observation, from: nil)
    }
}
