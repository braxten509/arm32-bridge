// Writing a long video in segments that can be taken up again after a stop.
//
// Used by games that save long recordings or exports.
// Uses the asset writing planner and its requests.
//
// Main parts, in order: calling Objective-C, the planner, the segment result, track plans, segment requests.

import AVFoundation
import CoreMedia
import Foundation
import VideoToolbox
@_exported import AVFoundation

/// The code of an Objective-C method, so calls compile whatever Swift name the kit gives them.
private func lookupMethod<Function>(
    of object: AnyClass, _ name: String, as type: Function.Type
) -> (Function, Selector)? {
    let selector = NSSelectorFromString(name)
    guard let found = class_getInstanceMethod(object, selector) else { return nil }
    return (unsafeBitCast(method_getImplementation(found), to: Function.self), selector)
}

private func allocate(_ type: AnyClass) -> Unmanaged<AnyObject>? {
    (type as AnyObject).perform(NSSelectorFromString("alloc"))
}

// Lets an initializer hand back the object made by the Objective-C maker.
private protocol PlanReplacing {}

extension PlanReplacing {
    init(replacement: Self) { self = replacement }
}

extension AVAssetWritingPlanner: PlanReplacing {}
extension AVAssetVideoTrackPlan: PlanReplacing {}

extension AVAssetWritingPlanner {
    public convenience init(directoryForTemporaryFiles: URL) throws {
        typealias Maker = @convention(c) (
            AnyObject, Selector, NSURL, UnsafeMutablePointer<NSError?>
        ) -> Unmanaged<AnyObject>?
        var failure: NSError?
        guard let (make, selector) = lookupMethod(
            of: AVAssetWritingPlanner.self, "initWithDirectoryForTemporaryFiles:error:", as: Maker.self),
            let blank = allocate(AVAssetWritingPlanner.self),
            let made = make(
                blank.takeUnretainedValue(), selector, directoryForTemporaryFiles as NSURL, &failure
            )?.takeRetainedValue()
        else { throw failure ?? AVError(.unknown) as Error }
        self.init(replacement: made as! Self)
    }

    public static func segmentBoundaryGuidelinesForVideo(
        codecType: AVVideoCodecType, encoderSpecification: [String: any Sendable]
    ) -> AVAssetWritingPlanner.SegmentBoundaryGuidelines {
        let selector = NSSelectorFromString("segmentBoundaryGuidelinesForVideoWithCodecType:encoderSpecification:")
        let found = (AVAssetWritingPlanner.self as AnyObject).perform(
            selector, with: codecType.rawValue, with: encoderSpecification as NSDictionary)
        return found!.takeUnretainedValue() as! AVAssetWritingPlanner.SegmentBoundaryGuidelines
    }

    public enum SegmentResult {
        case success
        case successWithState(Data)
        case cancelled
    }

    public func plan(
        _ trackPlan: AVAssetTrackPlan,
        segmentHandler: @escaping @Sendable (
            _ request: AVPlannedSegmentWritingRequest
        ) async throws -> AVAssetWritingPlanner.SegmentResult
    ) {
        typealias Reply = @convention(block) (Int, NSData?, NSError?) -> Void
        typealias Handler = @convention(block) (AVPlannedSegmentWritingRequest, @escaping Reply) -> Void
        typealias Planner = @convention(c) (AnyObject, Selector, AVAssetTrackPlan, Handler) -> Void
        guard let (plan, selector) = lookupMethod(
            of: type(of: self), "planTrack:segmentHandler:", as: Planner.self)
        else { return }
        plan(self, selector, trackPlan) { request, reply in
            nonisolated(unsafe) let asked = request
            nonisolated(unsafe) let answer = reply
            Task {
                do {
                    switch try await segmentHandler(asked) {
                    case .success: answer(0, nil, nil)
                    case .successWithState(let state): answer(1, state as NSData, nil)
                    case .cancelled: answer(2, nil, nil)
                    }
                } catch {
                    answer(3, nil, error as NSError)
                }
            }
        }
    }

    public func executePlan() async throws -> AVComposition {
        typealias Reply = @convention(block) (AVComposition?, NSError?) -> Void
        typealias Runner = @convention(c) (AnyObject, Selector, Reply) -> Void
        guard let (run, selector) = lookupMethod(
            of: type(of: self), "executePlanWithCompletionHandler:", as: Runner.self)
        else { throw AVError(.unknown) }
        return try await withCheckedThrowingContinuation { continuation in
            run(self, selector) { composition, failure in
                if let composition = composition {
                    continuation.resume(returning: composition)
                } else {
                    continuation.resume(throwing: failure ?? AVError(.unknown) as Error)
                }
            }
        }
    }
}

extension AVAssetVideoTrackPlan {
    public convenience init(
        videoCodecType: AVVideoCodecType, encoderSpecification: [String: any Sendable]? = nil,
        mediaType: AVMediaType, segmentConfigurations: [AVPlannedVideoSegmentConfiguration],
        assemblyTrackID: CMPersistentTrackID
    ) {
        typealias Maker = @convention(c) (
            AnyObject, Selector, NSString, NSDictionary?, NSString, NSArray, CMPersistentTrackID
        ) -> Unmanaged<AnyObject>
        let name = "initWithVideoCodecType:encoderSpecification:mediaType:segmentConfigurations:assemblyTrackID:"
        let (make, selector) = lookupMethod(of: AVAssetVideoTrackPlan.self, name, as: Maker.self)!
        let made = make(
            allocate(AVAssetVideoTrackPlan.self)!.takeUnretainedValue(), selector,
            videoCodecType.rawValue as NSString, encoderSpecification.map { $0 as NSDictionary },
            mediaType.rawValue as NSString, segmentConfigurations as NSArray, assemblyTrackID
        ).takeRetainedValue()
        self.init(replacement: made as! Self)
    }
}

extension AVPlannedVideoSegmentWritingRequest {
    public func makeResumableWriterInput(
        for mediaType: AVMediaType, outputSettings: [String: any Sendable]? = nil,
        sourceFormatHint: CMFormatDescription? = nil
    ) throws -> AVAssetWriterInput {
        typealias Maker = @convention(c) (
            AnyObject, Selector, NSString, NSDictionary?, CMFormatDescription?, UnsafeMutablePointer<NSError?>
        ) -> Unmanaged<AVAssetWriterInput>?
        var failure: NSError?
        let name = "makeResumableWriterInputForMediaType:outputSettings:sourceFormatHint:error:"
        guard let (make, selector) = lookupMethod(of: type(of: self), name, as: Maker.self),
            let input = make(
                self, selector, mediaType.rawValue as NSString, outputSettings.map { $0 as NSDictionary },
                sourceFormatHint, &failure
            )?.takeUnretainedValue()
        else { throw failure ?? AVError(.unknown) as Error }
        return input
    }

    public func createResumableCompressionSession(
        width: Int32, height: Int32, codecType: CMVideoCodecType,
        encoderSpecification: [String: any Sendable]? = nil,
        sourceImageBufferAttributes: [String: any Sendable]? = nil,
        outputHandler: @escaping @Sendable (OSStatus, VTEncodeInfoFlags, CMSampleBuffer?) -> Void
    ) throws -> VTCompressionSession {
        typealias Output = @convention(block) (OSStatus, UInt32, CMSampleBuffer?) -> Void
        typealias Maker = @convention(c) (
            AnyObject, Selector, Int32, Int32, CMVideoCodecType, NSDictionary?, NSDictionary?, Output,
            UnsafeMutablePointer<NSError?>
        ) -> Unmanaged<VTCompressionSession>?
        let name = "createResumableCompressionSessionWithWidth:height:codecType:encoderSpecification:"
            + "sourceImageBufferAttributes:outputHandler:error:"
        var failure: NSError?
        let handler: Output = { status, flags, sample in
            outputHandler(status, VTEncodeInfoFlags(rawValue: flags), sample)
        }
        guard let (make, selector) = lookupMethod(of: type(of: self), name, as: Maker.self),
            let session = make(
                self, selector, width, height, codecType, encoderSpecification.map { $0 as NSDictionary },
                sourceImageBufferAttributes.map { $0 as NSDictionary }, handler, &failure
            )?.takeUnretainedValue()
        else { throw failure ?? AVError(.unknown) as Error }
        return session
    }
}
