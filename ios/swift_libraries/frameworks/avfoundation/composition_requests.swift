// What a game's own video compositor asks for and hands back, and the newer facts of a composition.
//
// Used by games that draw video frames themselves while editing or playing.
// Uses the composition request, render context and composition objects.
//
// Main parts, in order: extra facts of a composition, source pictures, finished pictures, new pictures.

import AVFoundation
import CoreMedia
import CoreVideo
import Foundation
@_exported import AVFoundation

/// Values the Objective-C objects have no place for, kept beside each composition.
final class CompositionFacts {
    var sampleDataTracks: [CMPersistentTrackID] = []
    var outputBuffers: [[CMTag]]?
    var spatialConfigurations: [AVSpatialVideoConfiguration] = []

    private static let key = UnsafeMutableRawPointer.allocate(byteCount: 1, alignment: 1)

    static func of(_ composition: AVVideoComposition) -> CompositionFacts {
        if let kept = objc_getAssociatedObject(composition, key) as? CompositionFacts { return kept }
        let made = CompositionFacts()
        objc_setAssociatedObject(composition, key, made, .OBJC_ASSOCIATION_RETAIN)
        return made
    }
}

extension AVVideoComposition {
    @objc(_sourceSampleDataTrackIDs) public dynamic var sourceSampleDataTrackIDs: [CMPersistentTrackID] {
        CompositionFacts.of(self).sampleDataTracks
    }

    public var outputBufferDescription: [[CMTag]]? { CompositionFacts.of(self).outputBuffers }

    public var spatialVideoConfigurations: [AVSpatialVideoConfiguration] {
        CompositionFacts.of(self).spatialConfigurations
    }
}

extension AVMutableVideoComposition {
    @objc(_sourceSampleDataTrackIDs) public override dynamic var sourceSampleDataTrackIDs: [CMPersistentTrackID] {
        get { CompositionFacts.of(self).sampleDataTracks }
        set { CompositionFacts.of(self).sampleDataTracks = newValue }
    }
}

private func send(_ object: NSObject, _ name: String, _ argument: CMPersistentTrackID) -> AnyObject? {
    typealias Getter = @convention(c) (AnyObject, Selector, CMPersistentTrackID) -> Unmanaged<AnyObject>?
    let selector = NSSelectorFromString(name)
    guard let method = class_getInstanceMethod(type(of: object), selector) else { return nil }
    let get = unsafeBitCast(method_getImplementation(method), to: Getter.self)
    return get(object, selector, argument)?.takeUnretainedValue()
}

extension AVAsynchronousVideoCompositionRequest {
    public func sourceTaggedDynamicBuffers(byTrackID trackID: CMPersistentTrackID) -> [CMTaggedDynamicBuffer]? {
        guard let group = send(self, "sourceTaggedBufferGroupByTrackID:", trackID) else { return nil }
        return _taggedBuffers(in: group).map { CMTaggedDynamicBuffer(unsafeBuffer: $0) }
    }

    public func sourceReadOnlyPixelBuffer(byTrackID trackID: CMPersistentTrackID) -> CVReadOnlyPixelBuffer? {
        sourceFrame(byTrackID: trackID).map { CVReadOnlyPixelBuffer(unsafeBuffer: $0) }
    }

    public func sourceReadySampleBuffer(
        byTrackID trackID: CMPersistentTrackID
    ) -> CMReadySampleBuffer<CMSampleBuffer.DynamicContent>? {
        sourceSampleBuffer(byTrackID: trackID).map {
            CMReadySampleBuffer<CMSampleBuffer.DynamicContent>(unsafeBuffer: $0)
        }
    }

    public func finish(withComposedPixelBuffer readOnlyPixelBuffer: CVReadOnlyPixelBuffer) {
        readOnlyPixelBuffer.withUnsafeBuffer { finish(withComposedVideoFrame: $0) }
    }

    public func finish(withComposedTaggedBuffers taggedBuffers: [CMTaggedDynamicBuffer]) {
        typealias Finisher = @convention(c) (AnyObject, Selector, AnyObject) -> Void
        let selector = NSSelectorFromString("finishWithComposedTaggedBufferGroup:")
        let buffers = taggedBuffers.withUnsafeTaggedBuffers { $0 }
        guard let method = class_getInstanceMethod(type(of: self), selector),
            let group = _taggedBufferGroup(buffers)
        else {
            // A kit without tagged groups shows the first picture alone.
            if case .pixelBuffer(let pixels)? = taggedBuffers.first?.content {
                finish(withComposedPixelBuffer: pixels)
            } else {
                finish(with: AVError(.unknown))
            }
            return
        }
        unsafeBitCast(method_getImplementation(method), to: Finisher.self)(self, selector, group)
    }

    public func attach(
        _ spatialVideoConfiguration: AVSpatialVideoConfiguration, to pixelBuffer: inout CVMutablePixelBuffer
    ) throws {
        var facts: [String: Any] = [:]
        facts["HorizontalFieldOfView"] = spatialVideoConfiguration.horizontalFieldOfView
        facts["StereoCameraBaseline"] = spatialVideoConfiguration.cameraSystemBaseline
        facts["HorizontalDisparityAdjustment"] = spatialVideoConfiguration.disparityAdjustment
        facts["CameraCalibrationDataLensCollection"] =
            spatialVideoConfiguration.cameraCalibrationDataLensCollection?.rawValue
        pixelBuffer.withUnsafeBuffer { buffer in
            for (name, value) in facts {
                CVBufferSetAttachment(buffer, name as CFString, value as AnyObject, .shouldPropagate)
            }
        }
    }
}

extension AVVideoCompositionRenderContext {
    public func makeMutablePixelBuffer() throws -> CVMutablePixelBuffer {
        guard let buffer = newPixelBuffer() else { throw AVError(.outOfMemory) }
        return CVMutablePixelBuffer(unsafeBuffer: buffer)
    }
}
