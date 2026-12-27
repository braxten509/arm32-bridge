// Tagged buffers in their C form: one sample buffer that holds several pictures, told apart by tags.
//
// Used by games that record or play stereo and layered video.
// Uses CoreMedia's tag collection and tagged buffer group calls.
//
// Main parts, in order: the C tag, the optional calls, building a group sample, reading one.

import CoreVideo
import Foundation
@_exported import CoreMedia

/// A tag as the C calls lay it out.
private struct RawTag {
    var category: FourCharCode
    var kind: UInt32
    var value: UInt64

    init(_ tag: CMTag) {
        category = tag.rawCategory
        switch tag.rawTagValue {
        case .int64(let number):
            kind = 2
            value = UInt64(bitPattern: number)
        case .float64(let number):
            kind = 3
            value = number.bitPattern
        case .osType(let code):
            kind = 5
            value = UInt64(code)
        case .flags(let bits):
            kind = 7
            value = bits
        }
    }

    var tag: CMTag {
        let wrapped: CMTag.Value
        switch kind {
        case 3: wrapped = .float64(Double(bitPattern: value))
        case 5: wrapped = .osType(OSType(truncatingIfNeeded: value))
        case 7: wrapped = .flags(value)
        default: wrapped = .int64(Int64(bitPattern: value))
        }
        return CMTag(rawCategory: category, rawTagValue: wrapped)
    }
}

private func call<Function>(_ name: String, as type: Function.Type) -> Function? {
    guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), name) else { return nil }
    return unsafeBitCast(symbol, to: Function.self)
}

private typealias CollectionMaker = @convention(c) (
    CFAllocator?, UnsafeRawPointer?, Int, UnsafeMutablePointer<Unmanaged<AnyObject>?>
) -> OSStatus
private typealias GroupMaker = @convention(c) (
    CFAllocator?, CFArray, CFArray, UnsafeMutablePointer<Unmanaged<AnyObject>?>
) -> OSStatus
private typealias DescriptionMaker = @convention(c) (
    CFAllocator?, AnyObject, UnsafeMutablePointer<Unmanaged<CMFormatDescription>?>
) -> OSStatus
private typealias ExtendedDescriptionMaker = @convention(c) (
    CFAllocator?, AnyObject, CFDictionary, UnsafeMutablePointer<Unmanaged<CMFormatDescription>?>
) -> OSStatus
private typealias GroupMatcher = @convention(c) (CMFormatDescription, AnyObject) -> UInt8
private typealias CollectionsCopier = @convention(c) (
    CMFormatDescription, UnsafeMutablePointer<Unmanaged<CFArray>?>
) -> OSStatus
private typealias SampleMaker = @convention(c) (
    CFAllocator?, AnyObject, CMTime, CMTime, CMFormatDescription,
    UnsafeMutablePointer<Unmanaged<CMSampleBuffer>?>
) -> OSStatus
private typealias GroupGetter = @convention(c) (CMSampleBuffer) -> Unmanaged<AnyObject>?
private typealias Counter = @convention(c) (AnyObject) -> Int
private typealias ObjectAt = @convention(c) (AnyObject, Int) -> Unmanaged<AnyObject>?
private typealias TagReader = @convention(c) (
    AnyObject, UnsafeMutableRawPointer, Int, UnsafeMutablePointer<Int>
) -> OSStatus

private func collection(_ tags: [CMTag]) -> AnyObject? {
    guard let make = call("CMTagCollectionCreate", as: CollectionMaker.self) else { return nil }
    let raw = tags.map(RawTag.init)
    var made: Unmanaged<AnyObject>?
    _ = raw.withUnsafeBytes { make(kCFAllocatorDefault, $0.baseAddress, raw.count, &made) }
    return made?.takeRetainedValue()
}

private func group(_ buffers: [CMTaggedBuffer]) -> AnyObject? {
    guard let make = call("CMTaggedBufferGroupCreate", as: GroupMaker.self) else { return nil }
    let collections = buffers.compactMap { collection($0.tags) }
    let objects: [AnyObject] = buffers.map {
        switch $0.buffer {
        case .sampleBuffer(let sample): return sample
        case .pixelBuffer(let pixels): return pixels
        }
    }
    var made: Unmanaged<AnyObject>?
    _ = make(kCFAllocatorDefault, collections as CFArray, objects as CFArray, &made)
    return made?.takeRetainedValue()
}

/// The format description of a group of tagged buffers.
func taggedGroupFormat(_ buffers: [CMTaggedBuffer], extensions: CFDictionary? = nil) -> CMFormatDescription? {
    let prefix = "CMTaggedBufferGroupFormatDescriptionCreateForTaggedBufferGroup"
    guard let made = group(buffers) else { return nil }
    var description: Unmanaged<CMFormatDescription>?
    if let extensions = extensions,
        let make = call(prefix + "WithExtensions", as: ExtendedDescriptionMaker.self) {
        _ = make(kCFAllocatorDefault, made, extensions, &description)
    } else if let make = call(prefix, as: DescriptionMaker.self) {
        _ = make(kCFAllocatorDefault, made, &description)
    }
    return description?.takeRetainedValue()
}

/// Whether a format description describes a group like these buffers.
func taggedGroupMatches(_ description: CMFormatDescription, _ buffers: [CMTaggedBuffer]) -> Bool {
    let name = "CMTaggedBufferGroupFormatDescriptionMatchesTaggedBufferGroup"
    guard let matches = call(name, as: GroupMatcher.self), let made = group(buffers) else { return false }
    return matches(description, made) != 0
}

/// The tag lists a video format description carries, one per picture it holds.
func tagCollections(of description: CMFormatDescription) -> [[CMTag]]? {
    let name = "CMVideoFormatDescriptionCopyTagCollectionArray"
    guard let copy = call(name, as: CollectionsCopier.self) else { return nil }
    var found: Unmanaged<CFArray>?
    guard copy(description, &found) == 0, let array = found?.takeRetainedValue() else { return nil }
    return (array as [AnyObject]).map { tags(of: $0) }
}

/// One sample buffer holding all of the tagged buffers.
func taggedGroupSample(
    _ buffers: [CMTaggedBuffer], at time: CMTime, duration: CMTime, format: CMFormatDescription?
) -> CMSampleBuffer? {
    guard let make = call("CMSampleBufferCreateForTaggedBufferGroup", as: SampleMaker.self),
        let made = group(buffers), let description = format ?? taggedGroupFormat(buffers)
    else { return nil }
    var sample: Unmanaged<CMSampleBuffer>?
    _ = make(kCFAllocatorDefault, made, time, duration, description, &sample)
    return sample?.takeRetainedValue()
}

private func tags(of tagCollection: AnyObject) -> [CMTag] {
    guard let count = call("CMTagCollectionGetCount", as: Counter.self),
        let read = call("CMTagCollectionGetTags", as: TagReader.self)
    else { return [] }
    let total = count(tagCollection)
    var raw = [RawTag](repeating: RawTag(CMTag(rawCategory: 0, rawTagValue: .int64(0))), count: total)
    var copied = 0
    _ = raw.withUnsafeMutableBytes { read(tagCollection, $0.baseAddress!, total, &copied) }
    return raw.prefix(copied).map { $0.tag }
}

/// The tagged buffers a sample buffer holds; empty when it holds no group.
func taggedContents(of sample: CMSampleBuffer) -> [CMTaggedBuffer] {
    guard let getGroup = call("CMSampleBufferGetTaggedBufferGroup", as: GroupGetter.self),
        let found = getGroup(sample)?.takeUnretainedValue()
    else { return [] }
    return _taggedBuffers(in: found)
}

// The names that follow are for AVFoundation, which passes groups and tag lists to its own objects.

public func _taggedBuffers(in found: AnyObject) -> [CMTaggedBuffer] {
    guard let count = call("CMTaggedBufferGroupGetCount", as: Counter.self),
        let collectionAt = call("CMTaggedBufferGroupGetCMTagCollectionAtIndex", as: ObjectAt.self),
        let sampleAt = call("CMTaggedBufferGroupGetCMSampleBufferAtIndex", as: ObjectAt.self),
        let pixelsAt = call("CMTaggedBufferGroupGetCVPixelBufferAtIndex", as: ObjectAt.self)
    else { return [] }
    return (0..<count(found)).compactMap { index in
        let labels = collectionAt(found, index).map { tags(of: $0.takeUnretainedValue()) } ?? []
        if let pixels = pixelsAt(found, index)?.takeUnretainedValue() {
            return CMTaggedBuffer(tags: labels, pixelBuffer: pixels as! CVPixelBuffer)
        }
        if let inner = sampleAt(found, index)?.takeUnretainedValue() {
            return CMTaggedBuffer(tags: labels, sampleBuffer: inner as! CMSampleBuffer)
        }
        return nil
    }
}

public func _taggedBufferGroup(_ buffers: [CMTaggedBuffer]) -> AnyObject? { group(buffers) }

public func _tagCollection(_ tags: [CMTag]) -> AnyObject? { collection(tags) }

public func _tags(in tagCollection: AnyObject) -> [CMTag] { tags(of: tagCollection) }
