// Making block buffers, the byte holders under media samples.
//
// Used by games that feed compressed audio or video to the media kits.
// Uses CoreMedia's block buffer calls.
//
// Main parts, in order: the shared protocol and its slices, errors and flags, makers, adding bytes.

import Foundation
@_exported import CoreMedia

public protocol CMBlockBufferProtocol {
    var owner: CMBlockBuffer { get }
    var startIndex: Int { get }
    var endIndex: Int { get }
}

extension CMBlockBuffer {
    public struct Slice: CMBlockBufferProtocol {
        public let owner: CMBlockBuffer
        public let startIndex: Int
        public let endIndex: Int
    }
}

extension CMBlockBuffer: CMBlockBufferProtocol {
    public var owner: CMBlockBuffer { self }
    public var startIndex: Int { 0 }
    public var endIndex: Int { CMBlockBufferGetDataLength(self) }
}

extension CMBlockBufferProtocol {
    public subscript(bounds: Range<Int>) -> CMBlockBuffer.Slice {
        precondition(bounds.lowerBound >= startIndex && bounds.upperBound <= endIndex)
        return CMBlockBuffer.Slice(owner: owner, startIndex: bounds.lowerBound, endIndex: bounds.upperBound)
    }

    public subscript(bounds: ClosedRange<Int>) -> CMBlockBuffer.Slice {
        self[bounds.lowerBound..<bounds.upperBound + 1]
    }

    public subscript(bounds: PartialRangeUpTo<Int>) -> CMBlockBuffer.Slice {
        self[startIndex..<bounds.upperBound]
    }

    public subscript(bounds: PartialRangeThrough<Int>) -> CMBlockBuffer.Slice {
        self[startIndex..<bounds.upperBound + 1]
    }

    public subscript(bounds: PartialRangeFrom<Int>) -> CMBlockBuffer.Slice {
        self[bounds.lowerBound..<endIndex]
    }

    public subscript(bounds: UnboundedRange) -> CMBlockBuffer.Slice {
        self[startIndex..<endIndex]
    }
}

extension CMBlockBuffer {
    public typealias CustomBlockAllocator = (Int) -> UnsafeMutableRawPointer?
    public typealias CustomBlockDeallocator = (UnsafeMutableRawPointer, Int) -> Void

    public struct Error: Sendable {
        public static let structureAllocationFailed = mediaError(-12700)
        public static let blockAllocationFailed = mediaError(-12701)
        public static let badCustomBlockSource = mediaError(-12702)
        public static let badOffsetParameter = mediaError(-12703)
        public static let badLengthParameter = mediaError(-12704)
        public static let badPointerParameter = mediaError(-12705)
        public static let emptyBlockBuffer = mediaError(-12706)
        public static let unallocatedBlock = mediaError(-12707)
        public static let insufficientSpace = mediaError(-12708)
    }

    public struct Flags: OptionSet, Sendable {
        public let rawValue: UInt32

        public init(rawValue: UInt32) { self.rawValue = rawValue }

        public static let assureMemoryNow = Flags(rawValue: 1)
        public static let alwaysCopyData = Flags(rawValue: 2)
        public static let dontOptimizeDepth = Flags(rawValue: 4)
        public static let permitEmptyReference = Flags(rawValue: 8)
    }

    public static var typeID: CFTypeID { CMBlockBufferGetTypeID() }

    public var isEmpty: Bool { CMBlockBufferIsEmpty(self) }

    public func assureBlockMemory() throws {
        try checkMediaStatus(CMBlockBufferAssureBlockMemory(self))
    }
}

private final class Release {
    let run: CMBlockBuffer.CustomBlockDeallocator
    init(_ run: @escaping CMBlockBuffer.CustomBlockDeallocator) { self.run = run }
}

// A source that calls back into the closure once, when CoreMedia lets the block go.
private func blockSource(
    _ deallocator: @escaping CMBlockBuffer.CustomBlockDeallocator
) -> CMBlockBufferCustomBlockSource {
    CMBlockBufferCustomBlockSource(
        version: kCMBlockBufferCustomBlockSourceVersion, AllocateBlock: nil,
        FreeBlock: { context, block, size in
            Unmanaged<Release>.fromOpaque(context!).takeRetainedValue().run(block, size)
        },
        refCon: Unmanaged.passRetained(Release(deallocator)).toOpaque())
}

public protocol _CMBlockBufferInitTrampoline: _CMInitTrampoline where T == CMBlockBuffer {}

extension CMBlockBuffer: _CMBlockBufferInitTrampoline {
    public typealias T = CMBlockBuffer
}

extension _CMBlockBufferInitTrampoline {
    public init(capacity: Int = 0, flags: CMBlockBuffer.Flags = []) throws {
        var result: CMBlockBuffer?
        try checkMediaStatus(CMBlockBufferCreateEmpty(
            allocator: kCFAllocatorDefault, capacity: UInt32(capacity), flags: flags.rawValue,
            blockBufferOut: &result))
        self.init(referencing: result!)
    }

    public init(
        buffer: UnsafeMutableRawBufferPointer, allocator: CFAllocator? = kCFAllocatorDefault,
        flags: CMBlockBuffer.Flags = []
    ) throws {
        try self.init(flags: flags)
        try (self as! CMBlockBuffer).append(buffer: buffer, allocator: allocator, flags: flags)
    }

    public init(
        buffer: Slice<UnsafeMutableRawBufferPointer>, allocator: CFAllocator? = kCFAllocatorDefault,
        flags: CMBlockBuffer.Flags = []
    ) throws {
        try self.init(flags: flags)
        try (self as! CMBlockBuffer).append(buffer: buffer, allocator: allocator, flags: flags)
    }

    public init(
        length: Int, allocator: CFAllocator? = kCFAllocatorDefault, range: Range<Int>? = nil,
        flags: CMBlockBuffer.Flags = []
    ) throws {
        try self.init(flags: flags)
        try (self as! CMBlockBuffer).append(length: length, allocator: allocator, range: range, flags: flags)
    }

    public init(
        buffer: UnsafeMutableRawBufferPointer, deallocator: @escaping CMBlockBuffer.CustomBlockDeallocator,
        flags: CMBlockBuffer.Flags = []
    ) throws {
        try self.init(flags: flags)
        try (self as! CMBlockBuffer).append(buffer: buffer, deallocator: deallocator, flags: flags)
    }

    public init(
        buffer: Slice<UnsafeMutableRawBufferPointer>,
        deallocator: @escaping CMBlockBuffer.CustomBlockDeallocator, flags: CMBlockBuffer.Flags = []
    ) throws {
        try self.init(flags: flags)
        try (self as! CMBlockBuffer).append(buffer: buffer, deallocator: deallocator, flags: flags)
    }

    public init(
        length: Int, allocator: @escaping CMBlockBuffer.CustomBlockAllocator,
        deallocator: @escaping CMBlockBuffer.CustomBlockDeallocator, range: Range<Int>? = nil,
        flags: CMBlockBuffer.Flags = []
    ) throws {
        try self.init(flags: flags)
        try (self as! CMBlockBuffer).append(
            length: length, allocator: allocator, deallocator: deallocator, range: range, flags: flags)
    }

    public init<Source: CMBlockBufferProtocol>(bufferReference: Source, flags: CMBlockBuffer.Flags = []) throws {
        var result: CMBlockBuffer?
        try checkMediaStatus(CMBlockBufferCreateWithBufferReference(
            allocator: kCFAllocatorDefault, referenceBuffer: bufferReference.owner,
            offsetToData: bufferReference.startIndex,
            dataLength: bufferReference.endIndex - bufferReference.startIndex, flags: flags.rawValue,
            blockBufferOut: &result))
        self.init(referencing: result!)
    }
}

extension CMBlockBuffer {
    private func appendBlock(
        _ memory: UnsafeMutableRawPointer?, length: Int, allocator: CFAllocator?,
        custom: CMBlockBufferCustomBlockSource?, range: Range<Int>?, flags: Flags
    ) throws {
        let used = range ?? 0..<length
        var custom = custom
        let status: OSStatus
        if custom != nil {
            status = CMBlockBufferAppendMemoryBlock(
                self, memoryBlock: memory, length: length, blockAllocator: kCFAllocatorNull,
                customBlockSource: &custom!, offsetToData: used.lowerBound, dataLength: used.count,
                flags: flags.rawValue)
        } else {
            status = CMBlockBufferAppendMemoryBlock(
                self, memoryBlock: memory, length: length, blockAllocator: allocator, customBlockSource: nil,
                offsetToData: used.lowerBound, dataLength: used.count, flags: flags.rawValue)
        }
        try checkMediaStatus(status)
    }

    public func append(
        length: Int, allocator: CFAllocator? = kCFAllocatorDefault, range: Range<Int>? = nil, flags: Flags = []
    ) throws {
        try appendBlock(nil, length: length, allocator: allocator, custom: nil, range: range, flags: flags)
    }

    public func append(
        buffer: UnsafeMutableRawBufferPointer, allocator: CFAllocator? = kCFAllocatorDefault, flags: Flags = []
    ) throws {
        try appendBlock(
            buffer.baseAddress, length: buffer.count, allocator: allocator, custom: nil, range: nil, flags: flags)
    }

    public func append(
        buffer: Swift.Slice<UnsafeMutableRawBufferPointer>, allocator: CFAllocator? = kCFAllocatorDefault,
        flags: Flags = []
    ) throws {
        try appendBlock(
            buffer.base.baseAddress, length: buffer.base.count, allocator: allocator, custom: nil,
            range: buffer.startIndex..<buffer.endIndex, flags: flags)
    }

    public func append(
        length: Int, allocator: @escaping CustomBlockAllocator,
        deallocator: @escaping CustomBlockDeallocator, range: Range<Int>? = nil, flags: Flags = []
    ) throws {
        guard let memory = allocator(length) else { throw Error.blockAllocationFailed }
        try appendBlock(
            memory, length: length, allocator: nil, custom: blockSource(deallocator), range: range, flags: flags)
    }

    public func append(
        buffer: UnsafeMutableRawBufferPointer, deallocator: @escaping CustomBlockDeallocator, flags: Flags = []
    ) throws {
        try appendBlock(
            buffer.baseAddress, length: buffer.count, allocator: nil, custom: blockSource(deallocator), range: nil,
            flags: flags)
    }

    public func append(
        buffer: Swift.Slice<UnsafeMutableRawBufferPointer>, deallocator: @escaping CustomBlockDeallocator,
        flags: Flags = []
    ) throws {
        try appendBlock(
            buffer.base.baseAddress, length: buffer.base.count, allocator: nil, custom: blockSource(deallocator),
            range: buffer.startIndex..<buffer.endIndex, flags: flags)
    }

    public func append<Source: CMBlockBufferProtocol>(bufferReference: Source, flags: Flags = []) throws {
        try checkMediaStatus(CMBlockBufferAppendBufferReference(
            self, targetBBuf: bufferReference.owner, offsetToData: bufferReference.startIndex,
            dataLength: bufferReference.endIndex - bufferReference.startIndex, flags: flags.rawValue))
    }
}
