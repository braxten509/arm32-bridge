// Running frame processing and collecting the frames it makes.
//
// Used by games that offer smoother, sharper or cleaner video.
// Uses the frame processor and its parameter classes.
//
// Main parts, in order: read only frames, interpolation parameters, destination frames, processing.

import CoreMedia
import CoreVideo
import Foundation
@_exported import VideoToolbox

extension VTFrameProcessorFrame {
    public struct ReadOnlyFrame: Sendable {
        public var frame: CVReadOnlyPixelBuffer
        public var timeStamp: CMTime

        public init(frame: CVReadOnlyPixelBuffer, timeStamp: CMTime) {
            self.frame = frame
            self.timeStamp = timeStamp
        }
    }
}

// Lets an initializer hand back the object made by the Objective-C maker.
private protocol ParametersReplacing {}

extension ParametersReplacing {
    init(replacement: Self) { self = replacement }
}

extension VTLowLatencyFrameInterpolationParameters: ParametersReplacing {}
extension VTFrameRateConversionParameters: ParametersReplacing {}

extension VTLowLatencyFrameInterpolationParameters {
    public convenience init?(
        sourceFrame: VTFrameProcessorFrame, previousFrame: VTFrameProcessorFrame, interpolationPhase: [Float],
        destinationFrames: [VTFrameProcessorFrame]
    ) {
        typealias Maker = @convention(c) (
            AnyObject, Selector, VTFrameProcessorFrame, VTFrameProcessorFrame, NSArray, NSArray
        ) -> Unmanaged<AnyObject>?
        let phases = interpolationPhase.map { NSNumber(value: $0) } as NSArray
        let made = toolboxMake(
            VTLowLatencyFrameInterpolationParameters.self,
            "initWithSourceFrame:previousFrame:interpolationPhase:destinationFrames:", as: Maker.self
        ) { make, blank, selector in
            make(blank, selector, sourceFrame, previousFrame, phases, destinationFrames as NSArray)
        }
        guard let parameters = made as? Self else { return nil }
        self.init(replacement: parameters)
    }

    public var interpolationPhase: [Float] { toolboxNumbers(self, "interpolationPhase").map { $0.floatValue } }
}

extension VTFrameRateConversionParameters {
    public convenience init?(
        sourceFrame: VTFrameProcessorFrame, nextFrame: VTFrameProcessorFrame,
        opticalFlow: VTFrameProcessorOpticalFlow?, interpolationPhase: [Float],
        submissionMode: VTFrameRateConversionParameters.SubmissionMode,
        destinationFrames: [VTFrameProcessorFrame]
    ) {
        typealias Maker = @convention(c) (
            AnyObject, Selector, VTFrameProcessorFrame, VTFrameProcessorFrame, VTFrameProcessorOpticalFlow?,
            NSArray, Int, NSArray
        ) -> Unmanaged<AnyObject>?
        let phases = interpolationPhase.map { NSNumber(value: $0) } as NSArray
        let name = "initWithSourceFrame:nextFrame:opticalFlow:interpolationPhase:submissionMode:destinationFrames:"
        let made = toolboxMake(VTFrameRateConversionParameters.self, name, as: Maker.self) {
            make, blank, selector in
            make(
                blank, selector, sourceFrame, nextFrame, opticalFlow, phases, Int(submissionMode.rawValue),
                destinationFrames as NSArray)
        }
        guard let parameters = made as? Self else { return nil }
        self.init(replacement: parameters)
    }

    public var interpolationPhase: [Float] { toolboxNumbers(self, "interpolationPhase").map { $0.floatValue } }
}

extension VTFrameProcessorParameters {
    public var destinationFrame: VTFrameProcessorFrame? {
        toolboxObject(self as AnyObject, "destinationFrame") as? VTFrameProcessorFrame
    }

    public var destinationFrames: [VTFrameProcessorFrame]? {
        toolboxObject(self as AnyObject, "destinationFrames") as? [VTFrameProcessorFrame]
    }
}

extension VTFrameProcessor {
    public func process(
        parameters: any VTFrameProcessorParameters
    ) -> some AsyncSequence<VTFrameProcessorFrame.ReadOnlyFrame, any Error> {
        AsyncThrowingStream<VTFrameProcessorFrame.ReadOnlyFrame, any Error> { stream in
            typealias Output = @convention(block) (AnyObject?, CMTime, Bool, NSError?) -> Void
            typealias Runner = @convention(c) (AnyObject, Selector, AnyObject, Output) -> Void
            let selector = NSSelectorFromString("processWithParameters:frameOutputHandler:")
            guard let method = class_getInstanceMethod(type(of: self), selector) else {
                stream.finish(throwing: NSError(domain: NSOSStatusErrorDomain, code: -12900))
                return
            }
            let run = unsafeBitCast(method_getImplementation(method), to: Runner.self)
            let frames = parameters.destinationFrames ?? parameters.destinationFrame.map { [$0] } ?? []
            nonisolated(unsafe) let destinations = frames
            let handler: Output = { _, time, isFinal, failure in
                if let failure = failure {
                    stream.finish(throwing: failure)
                    return
                }
                let made = destinations.first { CMTimeCompare($0.presentationTimeStamp, time) == 0 }
                if let made = made ?? destinations.first {
                    let pixels = CVReadOnlyPixelBuffer(unsafeBuffer: made.buffer)
                    stream.yield(VTFrameProcessorFrame.ReadOnlyFrame(frame: pixels, timeStamp: time))
                }
                if isFinal { stream.finish() }
            }
            run(self, selector, parameters as AnyObject, handler)
        }
    }
}
