// Pulling decoded pictures out of a player, also both pictures of two-eye video.
//
// Used by games that draw video themselves.
// Uses the player's outputs, pixel buffers and CoreMedia's tag lists and tagged groups.
//
// Main parts, in order: single pictures, caption pictures, decoded samples in order, tagged pictures,
// the output specification.

import AVFoundation
import CoreMedia
import CoreVideo
import Foundation
@_exported import AVFoundation

extension AVPlayerItemVideoOutput {
    public convenience init(pixelBufferAttributes: CVPixelBufferAttributes) {
        let settings: [String: Any]? = pixelBufferAttributes.dictionaryRepresentation
        self.init(pixelBufferAttributes: settings)
    }

    public func pixelBufferAndDisplayTime(
        forItemTime itemTime: CMTime
    ) -> (pixelBuffer: CVReadOnlyPixelBuffer?, itemTimeForDisplay: CMTime) {
        var shown = CMTime.invalid
        let found: CVPixelBuffer? = copyPixelBuffer(forItemTime: itemTime, itemTimeForDisplay: &shown)
        return (found.map { CVReadOnlyPixelBuffer(unsafeBuffer: $0) }, shown)
    }
}

extension AVPlayerLayer {
    public func displayedReadOnlyPixelBuffer() -> CVReadOnlyPixelBuffer? {
        let found: CVPixelBuffer? = copyDisplayedPixelBuffer()
        return found.map { CVReadOnlyPixelBuffer(unsafeBuffer: $0) }
    }
}

extension AVRenderedCaptionImage {
    public var readOnlyPixelBuffer: CVReadOnlyPixelBuffer { CVReadOnlyPixelBuffer(unsafeBuffer: pixelBuffer) }
}

extension CMReadySampleBuffer {
    public mutating func attach(contentKey: AVContentKey) throws {
        typealias Attacher = @convention(c) (
            CMSampleBuffer, AnyObject, UnsafeMutablePointer<NSError?>?
        ) -> Bool
        guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "AVSampleBufferAttachContentKey") else {
            throw AVError(.unknown)
        }
        let attach = unsafeBitCast(symbol, to: Attacher.self)
        var failure: NSError?
        let attached = withUnsafeSampleBuffer { attach($0, contentKey, &failure) }
        guard attached else { throw failure ?? AVError(.unknown) as Error }
    }
}

extension AVPlayerItemSampleBufferOutput {
    public struct SampleBufferInSequence: Sendable {
        public var sampleBuffer: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>
        public var sequenceWasRestarted: Bool

        public init(
            sampleBuffer: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>, sequenceWasRestarted: Bool
        ) {
            self.sampleBuffer = sampleBuffer
            self.sequenceWasRestarted = sequenceWasRestarted
        }
    }

    public func nextAvailableSampleBuffer() -> SampleBufferInSequence? {
        typealias Copier = @convention(c) (
            AnyObject, Selector, UnsafeMutablePointer<ObjCBool>
        ) -> Unmanaged<CMSampleBuffer>?
        let selector = NSSelectorFromString("copyNextSampleBufferWithSequenceRestarted:")
        guard let method = class_getInstanceMethod(type(of: self), selector) else { return nil }
        var restarted = ObjCBool(false)
        let copy = unsafeBitCast(method_getImplementation(method), to: Copier.self)
        guard let sample = copy(self, selector, &restarted)?.takeRetainedValue() else { return nil }
        return SampleBufferInSequence(
            sampleBuffer: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>(unsafeBuffer: sample),
            sequenceWasRestarted: restarted.boolValue)
    }

    public nonisolated func nextSampleBuffer() async -> SampleBufferInSequence? {
        typealias Asker = @convention(c) (AnyObject, Selector, @convention(block) () -> Void) -> Void
        let selector = NSSelectorFromString("requestNotificationWhenNextSampleBufferAvailable:")
        while !Task.isCancelled {
            if let found = nextAvailableSampleBuffer() { return found }
            guard let method = class_getInstanceMethod(type(of: self), selector) else { return nil }
            let ask = unsafeBitCast(method_getImplementation(method), to: Asker.self)
            await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
                ask(self, selector) { continuation.resume() }
            }
        }
        return nil
    }
}

private func object(_ source: NSObject, _ name: String) -> AnyObject? {
    let selector = NSSelectorFromString(name)
    return source.responds(to: selector) ? source.perform(selector)?.takeUnretainedValue() : nil
}

private func tagLists(_ source: NSObject, _ name: String) -> [[CMTag]] {
    (object(source, name) as? [AnyObject])?.map { _tags(in: $0) } ?? []
}

extension AVPlayerVideoOutput {
    public func taggedBuffers(
        forHostTime hostTime: CMTime
    ) -> (
        taggedBufferGroup: [CMTaggedBuffer], presentationTime: CMTime,
        activeConfiguration: AVPlayerVideoOutput.Configuration
    )? {
        typealias Copier = @convention(c) (
            AnyObject, Selector, CMTime, UnsafeMutablePointer<CMTime>,
            UnsafeMutablePointer<Unmanaged<AnyObject>?>
        ) -> Unmanaged<AnyObject>?
        let selector = NSSelectorFromString(
            "copyTaggedBufferGroupForHostTime:presentationTimeStamp:activeConfiguration:")
        guard let method = class_getInstanceMethod(type(of: self), selector) else { return nil }
        let copy = unsafeBitCast(method_getImplementation(method), to: Copier.self)
        var shown = CMTime.invalid
        var active: Unmanaged<AnyObject>?
        guard let group = copy(self, selector, hostTime, &shown, &active)?.takeRetainedValue(),
            let configuration = active?.takeUnretainedValue() as? AVPlayerVideoOutput.Configuration
        else { return nil }
        return (_taggedBuffers(in: group), shown, configuration)
    }

    public struct Sample: Sendable {
        public let taggedBuffers: [CMTaggedDynamicBuffer]
        public let presentationTime: CMTime
        public let activeConfiguration: AVPlayerVideoOutput.Configuration
    }

    public func sample(forHostTime hostTime: CMTime) -> Sample? {
        taggedBuffers(forHostTime: hostTime).map {
            Sample(
                taggedBuffers: $0.taggedBufferGroup.map { CMTaggedDynamicBuffer(unsafeBuffer: $0) },
                presentationTime: $0.presentationTime, activeConfiguration: $0.activeConfiguration)
        }
    }
}

extension AVPlayerVideoOutput.Configuration {
    public var dataChannelDescription: [[CMTag]] { tagLists(self, "dataChannelDescription") }
}

// Lets the initializer hand back the object made by the older Objective-C maker.
private protocol SpecificationReplacing {}

extension SpecificationReplacing {
    init(replacement: Self) { self = replacement }
}

extension AVVideoOutputSpecification: SpecificationReplacing {}

extension AVVideoOutputSpecification {
    public convenience init(tagCollections: [[CMTag]]) {
        typealias Maker = @convention(c) (AnyObject, Selector, NSArray) -> Unmanaged<AnyObject>
        let selector = NSSelectorFromString("initWithTagCollections:")
        let allocate = NSSelectorFromString("alloc")
        let blank = (AVVideoOutputSpecification.self as AnyObject).perform(allocate)!.takeUnretainedValue()
        let method = class_getInstanceMethod(AVVideoOutputSpecification.self, selector)!
        let make = unsafeBitCast(method_getImplementation(method), to: Maker.self)
        let lists = tagCollections.compactMap { _tagCollection($0) } as NSArray
        let made = make(blank, selector, lists).takeRetainedValue()
        self.init(replacement: made as! Self)
    }

    private func give(_ settings: [String: Any]?, _ name: String, _ tagCollection: [CMTag]) {
        typealias Setter = @convention(c) (AnyObject, Selector, NSDictionary?, AnyObject) -> Void
        let selector = NSSelectorFromString(name)
        guard let method = class_getInstanceMethod(type(of: self), selector),
            let list = _tagCollection(tagCollection)
        else { return }
        let set = unsafeBitCast(method_getImplementation(method), to: Setter.self)
        set(self, selector, settings as NSDictionary?, list)
    }

    public func setOutputPixelBufferAttributes(
        _ pixelBufferAttributes: [String: Any]?, for tagCollection: [CMTag]
    ) {
        give(pixelBufferAttributes, "setOutputPixelBufferAttributes:forTagCollection:", tagCollection)
    }

    public func setOutputSettings(_ outputSettings: [String: any Sendable]?, for tagCollection: [CMTag]) {
        give(outputSettings, "setOutputSettings:forTagCollection:", tagCollection)
    }

    public var preferredTagCollections: [[CMTag]] { tagLists(self, "preferredTagCollections") }
}

extension Array where Element == CMTag {
    public static func monoscopicForVideoOutput() -> [CMTag] {
        [.mediaType(.video), .stereoView(CMStereoViewComponents(rawValue: 0))]
    }

    public static func stereoscopicForVideoOutput() -> [CMTag] {
        [.mediaType(.video), .stereoView(CMStereoViewComponents(rawValue: 3))]
    }
}
