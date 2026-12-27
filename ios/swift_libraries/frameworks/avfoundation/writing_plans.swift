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

private typealias ErrorSlot = UnsafeMutablePointer<Unmanaged<NSError>?>
private typealias CompressionOutputBlock = @convention(block) (OSStatus, UInt32, CMSampleBuffer?) -> Void

/// Objective-C planner and segment-request selectors matching AVFoundation's headers.
@objc private protocol PlannerCalls: NSObjectProtocol {
    @objc(planTrack:withSegmentsGeneratedBy:)
    func planTrack(
        _ trackPlan: AVAssetTrackPlan,
        segmentsGeneratedBy handler: @escaping (AVPlannedSegmentWritingRequest) -> Void
    )
    @objc(executePlanWithCompletionHandler:)
    func executePlan(completionHandler: @escaping (AVComposition?, NSError?) -> Void)
}

@objc private protocol SegmentRequestCalls: NSObjectProtocol {
    @objc(finish)
    func finishSegment()
    @objc(finishWithClientState:)
    func finishSegment(clientState: NSData)
    @objc(finishWithError:)
    func finishSegment(error: NSError)
    @objc(cancel)
    func cancelSegment()
}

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
            AnyObject, Selector, NSURL, ErrorSlot
        ) -> Unmanaged<AnyObject>?
        var rawError: Unmanaged<NSError>?
        guard let (make, selector) = lookupMethod(
            of: AVAssetWritingPlanner.self, "initWithDirectoryForTemporaryFiles:error:", as: Maker.self),
            let blank = allocate(AVAssetWritingPlanner.self),
            let made = make(
                blank.takeUnretainedValue(), selector, directoryForTemporaryFiles as NSURL, &rawError
            )?.takeRetainedValue()
        else { throw rawError?.takeUnretainedValue() ?? AVError(.unknown) as Error }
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
        let planner = unsafeBitCast(self, to: (any PlannerCalls).self)
        planner.planTrack(trackPlan) { request in
            nonisolated(unsafe) let asked = request
            Task {
                let requestCalls = unsafeBitCast(asked, to: (any SegmentRequestCalls).self)
                do {
                    switch try await segmentHandler(asked) {
                    case .success:
                        requestCalls.finishSegment()
                    case .successWithState(let state):
                        requestCalls.finishSegment(clientState: state as NSData)
                    case .cancelled:
                        requestCalls.cancelSegment()
                    }
                } catch {
                    requestCalls.finishSegment(error: error as NSError)
                }
            }
        }
    }

    public func executePlan() async throws -> AVComposition {
        let planner = unsafeBitCast(self, to: (any PlannerCalls).self)
        return try await withCheckedThrowingContinuation { continuation in
            planner.executePlan { composition, failure in
                if let composition {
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
            AnyObject, Selector, NSString, NSDictionary?, CMFormatDescription?, ErrorSlot
        ) -> Unmanaged<AVAssetWriterInput>?
        let candidates = [
            "resumableAssetWriterInputWithMediaType:outputSettings:sourceFormatHint:error:",
            "makeResumableWriterInputForMediaType:outputSettings:sourceFormatHint:error:",
            "assetWriterInputWithMediaType:outputSettings:sourceFormatHint:error:",
        ]
        var rawError: Unmanaged<NSError>?
        for name in candidates {
            if let (make, selector) = lookupMethod(of: type(of: self), name, as: Maker.self) {
                guard let input = make(
                    self, selector, mediaType.rawValue as NSString,
                    outputSettings.map { $0 as NSDictionary }, sourceFormatHint, &rawError
                )?.takeUnretainedValue()
                else { throw rawError?.takeUnretainedValue() ?? AVError(.unknown) as Error }
                return input
            }
        }
        throw AVError(.unknown)
    }

    public func createResumableCompressionSession(
        width: Int32, height: Int32, codecType: CMVideoCodecType,
        encoderSpecification: [String: any Sendable]? = nil,
        sourceImageBufferAttributes: [String: any Sendable]? = nil,
        outputHandler: @escaping @Sendable (OSStatus, VTEncodeInfoFlags, CMSampleBuffer?) -> Void
    ) throws -> VTCompressionSession {
        typealias OutMaker = @convention(c) (
            AnyObject, Selector, CFAllocator?, Int32, Int32, CMVideoCodecType, NSDictionary?, NSDictionary?,
            CFAllocator?, CompressionOutputBlock, UnsafeMutablePointer<Unmanaged<VTCompressionSession>?>,
            ErrorSlot
        ) -> ObjCBool
        typealias DualAllocatorMaker = @convention(c) (
            AnyObject, Selector, CFAllocator?, Int32, Int32, CMVideoCodecType, NSDictionary?, NSDictionary?,
            CFAllocator?, CompressionOutputBlock, ErrorSlot
        ) -> Unmanaged<VTCompressionSession>?
        typealias AllocatorMaker = @convention(c) (
            AnyObject, Selector, CFAllocator?, Int32, Int32, CMVideoCodecType, NSDictionary?, NSDictionary?,
            CompressionOutputBlock, ErrorSlot
        ) -> Unmanaged<VTCompressionSession>?
        typealias DirectMaker = @convention(c) (
            AnyObject, Selector, Int32, Int32, CMVideoCodecType, NSDictionary?, NSDictionary?,
            CompressionOutputBlock, ErrorSlot
        ) -> Unmanaged<VTCompressionSession>?
        let encoder = encoderSpecification.map { $0 as NSDictionary }
        let attributes = sourceImageBufferAttributes.map { $0 as NSDictionary }
        let handler: CompressionOutputBlock = { status, flags, sample in
            outputHandler(status, VTEncodeInfoFlags(rawValue: flags), sample)
        }
        var rawError: Unmanaged<NSError>?
        let outName =
            "createResumableCompressionSessionWithAllocator:width:height:codecType:encoderSpecification:"
            + "sourceImageBufferAttributes:compressedDataAllocator:outputHandler:compressionSessionOut:error:"
        if let (make, selector) = lookupMethod(of: type(of: self), outName, as: OutMaker.self) {
            var created: Unmanaged<VTCompressionSession>?
            let succeeded = make(
                self, selector, nil, width, height, codecType, encoder, attributes, nil, handler, &created,
                &rawError)
            if succeeded.boolValue, let session = created?.takeRetainedValue() {
                return session
            }
            throw rawError?.takeUnretainedValue() ?? AVError(.unknown) as Error
        }
        let dualName =
            "createResumableCompressionSessionWithAllocator:width:height:codecType:encoderSpecification:"
            + "sourceImageBufferAttributes:compressedDataAllocator:outputHandler:error:"
        if let (make, selector) = lookupMethod(of: type(of: self), dualName, as: DualAllocatorMaker.self) {
            guard let session = make(
                self, selector, nil, width, height, codecType, encoder, attributes, nil, handler, &rawError
            )?.takeRetainedValue()
            else { throw rawError?.takeUnretainedValue() ?? AVError(.unknown) as Error }
            return session
        }
        let allocatorName =
            "createResumableCompressionSessionWithAllocator:width:height:codecType:encoderSpecification:"
            + "sourceImageBufferAttributes:outputHandler:error:"
        if let (make, selector) = lookupMethod(of: type(of: self), allocatorName, as: AllocatorMaker.self) {
            guard let session = make(
                self, selector, nil, width, height, codecType, encoder, attributes, handler, &rawError
            )?.takeRetainedValue()
            else { throw rawError?.takeUnretainedValue() ?? AVError(.unknown) as Error }
            return session
        }
        let directName =
            "createResumableCompressionSessionWithWidth:height:codecType:encoderSpecification:"
            + "sourceImageBufferAttributes:outputHandler:error:"
        if let (make, selector) = lookupMethod(of: type(of: self), directName, as: DirectMaker.self) {
            guard let session = make(
                self, selector, width, height, codecType, encoder, attributes, handler, &rawError
            )?.takeRetainedValue()
            else { throw rawError?.takeUnretainedValue() ?? AVError(.unknown) as Error }
            return session
        }
        throw AVError(.unknown)
    }
}
