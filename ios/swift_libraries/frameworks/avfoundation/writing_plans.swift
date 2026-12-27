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
private typealias CompressionOutputFunction = @convention(c) (
    UnsafeMutableRawPointer?, UnsafeMutableRawPointer?, OSStatus, VTEncodeInfoFlags, CMSampleBuffer?
) -> Void

private final class CompressionCallbackBox {
    let handler: @Sendable (OSStatus, VTEncodeInfoFlags, CMSampleBuffer?) -> Void
    init(_ handler: @escaping @Sendable (OSStatus, VTEncodeInfoFlags, CMSampleBuffer?) -> Void) {
        self.handler = handler
    }
}

private let compressionOutputTrampoline: CompressionOutputFunction = {
    refCon, _, status, infoFlags, sampleBuffer in
    guard let refCon else { return }
    let box = Unmanaged<CompressionCallbackBox>.fromOpaque(refCon).takeUnretainedValue()
    box.handler(status, infoFlags, sampleBuffer)
}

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

/// The code of an Objective-C instance method, so calls compile whatever Swift name the kit gives them.
private func lookupMethod<Function>(
    of object: AnyClass, _ name: String, as type: Function.Type
) -> (Function, Selector)? {
    let selector = NSSelectorFromString(name)
    guard let found = class_getInstanceMethod(object, selector) else { return nil }
    return (unsafeBitCast(method_getImplementation(found), to: Function.self), selector)
}

/// The code of an Objective-C class method.
private func lookupClassMethod<Function>(
    of object: AnyClass, _ name: String, as type: Function.Type
) -> (Function, Selector)? {
    let selector = NSSelectorFromString(name)
    guard let found = class_getClassMethod(object, selector) else { return nil }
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
        typealias Maker = @convention(c) (AnyObject, Selector, NSURL) -> Unmanaged<AnyObject>?
        guard let (make, selector) = lookupMethod(
            of: AVAssetWritingPlanner.self, "initWithDirectoryForTemporaryFiles:", as: Maker.self),
            let blank = allocate(AVAssetWritingPlanner.self),
            let made = make(
                blank.takeUnretainedValue(), selector, directoryForTemporaryFiles as NSURL
            )?.takeRetainedValue()
        else { throw AVError(.unknown) as Error }
        self.init(replacement: made as! Self)
    }

    public static func segmentBoundaryGuidelinesForVideo(
        codecType: AVVideoCodecType, encoderSpecification: [String: any Sendable]
    ) -> AVAssetWritingPlanner.SegmentBoundaryGuidelines {
        typealias Query = @convention(c) (
            AnyClass, Selector, NSString, NSDictionary?
        ) -> AVAssetWritingPlanner.SegmentBoundaryGuidelines
        let name = "segmentBoundaryGuidelinesForVideoCodecType:videoEncoderSpecification:"
        let (query, selector) = lookupClassMethod(of: AVAssetWritingPlanner.self, name, as: Query.self)!
        return query(
            AVAssetWritingPlanner.self, selector, codecType.rawValue as NSString,
            encoderSpecification as NSDictionary
        )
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
        let name = "resumableAssetWriterInputWithMediaType:outputSettings:sourceFormatHint:returningError:"
        var rawError: Unmanaged<NSError>?
        if let (make, selector) = lookupMethod(of: type(of: self), name, as: Maker.self) {
            guard let input = make(
                self, selector, mediaType.rawValue as NSString,
                outputSettings.map { $0 as NSDictionary }, sourceFormatHint, &rawError
            )?.takeUnretainedValue()
            else { throw rawError?.takeUnretainedValue() ?? AVError(.unknown) as Error }
            return input
        }
        throw AVError(.unknown)
    }

    public func createResumableCompressionSession(
        width: Int32, height: Int32, codecType: CMVideoCodecType,
        encoderSpecification: [String: any Sendable]? = nil,
        sourceImageBufferAttributes: [String: any Sendable]? = nil,
        outputHandler: @escaping @Sendable (OSStatus, VTEncodeInfoFlags, CMSampleBuffer?) -> Void
    ) throws -> VTCompressionSession {
        typealias Maker = @convention(c) (
            AnyObject, Selector, CFAllocator?, Int32, Int32, CMVideoCodecType, NSDictionary?, NSDictionary?,
            CFAllocator?, CompressionOutputFunction, UnsafeMutableRawPointer?, ErrorSlot
        ) -> Unmanaged<VTCompressionSession>?
        let name =
            "createResumableCompressionSessionWithAllocator:width:height:codecType:encoderSpecification:"
            + "sourceImageBufferAttributes:compressedDataAllocator:outputCallback:outputCallbackRefCon:returningError:"
        let encoder = encoderSpecification.map { $0 as NSDictionary }
        let attributes = sourceImageBufferAttributes.map { $0 as NSDictionary }
        var rawError: Unmanaged<NSError>?
        if let (make, selector) = lookupMethod(of: type(of: self), name, as: Maker.self) {
            let box = Unmanaged.passRetained(CompressionCallbackBox(outputHandler)).toOpaque()
            guard let session = make(
                self, selector, nil, width, height, codecType, encoder, attributes, nil,
                compressionOutputTrampoline, box, &rawError
            )?.takeRetainedValue()
            else {
                Unmanaged<CompressionCallbackBox>.fromOpaque(box).release()
                throw rawError?.takeUnretainedValue() ?? AVError(.unknown) as Error
            }
            return session
        }
        throw AVError(.unknown)
    }
}
