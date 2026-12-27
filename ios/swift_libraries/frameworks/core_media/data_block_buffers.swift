// Block buffers as Swift values: one that only grows by reference, one with a single writing owner.
//
// Used by games that build or read compressed audio and video.
// Uses CoreMedia's block buffer and memory pool calls.
//
// Main parts, in order: read only bytes and their regions, writable bytes and their regions, the pool.

import CoreVideo
import Foundation
@_exported import CoreMedia

public enum CMBlockBufferAttachmentKeyDefinitions: CVAttachmentKeyDefinitions {}

private func length(_ buffer: CMBlockBuffer) -> Int { CMBlockBufferGetDataLength(buffer) }

private func emptyBlock(_ capacity: Int) -> CMBlockBuffer {
    var made: CMBlockBuffer?
    CMBlockBufferCreateEmpty(
        allocator: kCFAllocatorDefault, capacity: UInt32(capacity), flags: 0, blockBufferOut: &made
    )
    return made!
}

/// Adds a reference to part of one buffer at the end of another.
private func refer(_ target: CMBlockBuffer, to source: CMBlockBuffer, _ range: Range<Int>, _ optimize: Bool) {
    if range.isEmpty { return }
    let flags = optimize ? 0 : kCMBlockBufferDontOptimizeDepthFlag
    CMBlockBufferAppendBufferReference(
        target, targetBBuf: source, offsetToData: range.lowerBound, dataLength: range.count, flags: flags
    )
}

private func copy(_ buffer: CMBlockBuffer, _ range: Range<Int>, to destination: UnsafeMutableRawPointer) {
    if range.isEmpty { return }
    CMBlockBufferCopyDataBytes(
        buffer, atOffset: range.lowerBound, dataLength: range.count, destination: destination
    )
}

private func write(_ buffer: CMBlockBuffer, _ source: UnsafeRawBufferPointer, at offset: Int) {
    guard let start = source.baseAddress, !source.isEmpty else { return }
    CMBlockBufferReplaceDataBytes(
        with: start, blockBuffer: buffer, offsetIntoDestination: offset, dataLength: source.count
    )
}

/// Where the run of bytes starting at an offset lies, and how long it is.
private func run(_ buffer: CMBlockBuffer, at offset: Int) -> UnsafeMutableRawBufferPointer? {
    var atOffset = 0
    var start: UnsafeMutablePointer<CChar>?
    let status = CMBlockBufferGetDataPointer(
        buffer, atOffset: offset, lengthAtOffsetOut: &atOffset, totalLengthOut: nil, dataPointerOut: &start
    )
    guard status == 0, let pointer = start else { return nil }
    return UnsafeMutableRawBufferPointer(start: UnsafeMutableRawPointer(pointer), count: atOffset)
}

private func runs(_ buffer: CMBlockBuffer) -> [(offset: Int, bytes: UnsafeMutableRawBufferPointer)] {
    var found: [(offset: Int, bytes: UnsafeMutableRawBufferPointer)] = []
    var offset = 0
    while offset < length(buffer), let bytes = run(buffer, at: offset), !bytes.isEmpty {
        found.append((offset: offset, bytes: bytes))
        offset += bytes.count
    }
    return found
}

private func byte(_ buffer: CMBlockBuffer, at position: Int) -> UInt8 {
    var value: UInt8 = 0
    withUnsafeMutableBytes(of: &value) { copy(buffer, position..<position + 1, to: $0.baseAddress!) }
    return value
}

private func contiguous(_ buffer: CMBlockBuffer, _ range: Range<Int>) -> UnsafeMutableRawBufferPointer? {
    if range.isEmpty { return UnsafeMutableRawBufferPointer(start: nil, count: 0) }
    guard let bytes = run(buffer, at: range.lowerBound), bytes.count >= range.count else { return nil }
    return UnsafeMutableRawBufferPointer(rebasing: bytes[0..<range.count])
}

public struct CMReadOnlyDataBlockBuffer: @unchecked Sendable {
    var block: CMBlockBuffer

    public init(unsafeBlockBuffer: sending CMBlockBuffer) { block = unsafeBlockBuffer }

    public init(subBlockCapacity: Int = 0) { block = emptyBlock(subBlockCapacity) }

    public init(_ source: consuming CMMutableDataBlockBuffer) { block = source.block }

    public init(_ data: Data) {
        let made = CMMutableDataBlockBuffer(count: data.count)
        data.withUnsafeBytes { write(made.block, $0, at: 0) }
        block = made.block
    }

    public init(_ dispatchData: DispatchData) { self.init(Data(dispatchData)) }

    public func withUnsafeBlockBuffer<R: ~Copyable>(
        _ body: (CMBlockBuffer) throws -> sending R
    ) rethrows -> sending R {
        try body(block)
    }

    public var isContiguous: Bool { contiguous(block, 0..<length(block)) != nil }

    public func withContiguousStorageIfAvailable<R>(
        _ body: (UnsafeRawBufferPointer) throws -> sending R
    ) rethrows -> sending R? {
        guard let bytes = contiguous(block, 0..<length(block)) else { return nil }
        return try body(UnsafeRawBufferPointer(bytes))
    }

    // Copies of this value share the C object, so appending makes a new one.
    private mutating func appendBlock(_ other: CMBlockBuffer, optimizeDepth: Bool) {
        let joined = emptyBlock(2)
        refer(joined, to: block, 0..<length(block), optimizeDepth)
        refer(joined, to: other, 0..<length(other), optimizeDepth)
        block = joined
    }

    public mutating func append(referenceOf other: CMReadOnlyDataBlockBuffer, optimizeDepth: Bool = true) {
        appendBlock(other.block, optimizeDepth: optimizeDepth)
    }

    public mutating func append(
        referenceOf other: consuming CMMutableDataBlockBuffer, optimizeDepth: Bool = true
    ) {
        appendBlock(other.block, optimizeDepth: optimizeDepth)
    }

    public static func + (a: CMReadOnlyDataBlockBuffer, b: CMReadOnlyDataBlockBuffer) -> CMReadOnlyDataBlockBuffer {
        var joined = a
        joined.append(referenceOf: b)
        return joined
    }

    public static func + (
        a: CMReadOnlyDataBlockBuffer, b: consuming CMMutableDataBlockBuffer
    ) -> CMReadOnlyDataBlockBuffer {
        var joined = a
        joined.append(referenceOf: b)
        return joined
    }

    public static func += (lhs: inout CMReadOnlyDataBlockBuffer, rhs: CMReadOnlyDataBlockBuffer) {
        lhs.append(referenceOf: rhs)
    }

    public static func += (lhs: inout CMReadOnlyDataBlockBuffer, rhs: consuming CMMutableDataBlockBuffer) {
        lhs.append(referenceOf: rhs)
    }
}

extension CMReadOnlyDataBlockBuffer: DataProtocol {
    public typealias Index = Int
    public typealias Indices = Range<Int>
    public typealias SubSequence = CMReadOnlyDataBlockBuffer

    public var isEmpty: Bool { length(block) == 0 }
    public var count: Int { length(block) }
    public var startIndex: Int { 0 }
    public var endIndex: Int { length(block) }
    public var indices: Range<Int> { 0..<length(block) }

    public var regions: [BlockRegion] {
        runs(block).map { BlockRegion(block: block, startIndex: $0.offset, count: $0.bytes.count) }
    }

    public subscript(position: Index) -> UInt8 { byte(block, at: position) }

    public subscript(range: Range<Index>) -> CMReadOnlyDataBlockBuffer {
        let part = emptyBlock(1)
        refer(part, to: block, range, true)
        return CMReadOnlyDataBlockBuffer(unsafeBlockBuffer: part)
    }

    @_disfavoredOverload
    public func withContiguousStorageIfAvailable<R>(
        _ body: (UnsafeBufferPointer<UInt8>) throws -> R
    ) rethrows -> R? {
        guard let bytes = contiguous(block, 0..<length(block)) else { return nil }
        return try body(UnsafeRawBufferPointer(bytes).bindMemory(to: UInt8.self))
    }

    public struct BlockRegion: DataProtocol, ContiguousBytes, @unchecked Sendable {
        public typealias Index = CMReadOnlyDataBlockBuffer.Index
        public typealias Indices = CMReadOnlyDataBlockBuffer.Indices

        let block: CMBlockBuffer
        public let startIndex: Int
        private let length: Int

        init(block: CMBlockBuffer, startIndex: Int, count: Int) {
            self.block = block
            self.startIndex = startIndex
            length = count
        }

        public var endIndex: Int { startIndex + length }
        public var count: Int { length }

        public subscript(position: Index) -> UInt8 { byte(block, at: position) }

        public var regions: CollectionOfOne<BlockRegion> { CollectionOfOne(self) }

        public func withUnsafeBytes<ResultType>(
            _ body: (UnsafeRawBufferPointer) throws -> ResultType
        ) rethrows -> ResultType {
            guard let bytes = contiguous(block, startIndex..<startIndex + length) else {
                return try body(UnsafeRawBufferPointer(start: nil, count: 0))
            }
            return try body(UnsafeRawBufferPointer(bytes))
        }

        public func withContiguousStorageIfAvailable<R>(
            _ body: (UnsafeBufferPointer<UInt8>) throws -> R
        ) rethrows -> R? {
            try withUnsafeBytes { try body($0.bindMemory(to: UInt8.self)) }
        }
    }
}

extension CMReadOnlyDataBlockBuffer {
    public typealias Attachments = CVAttachmentAccess<CMBlockBufferAttachmentKeyDefinitions>

    public var attachments: Attachments {
        _read { yield Attachments(block) }
        _modify {
            var access = Attachments(block)
            yield &access
        }
    }
}

public struct CMMutableDataBlockBuffer: ~Copyable, @unchecked Sendable {
    var block: CMBlockBuffer

    public init(unsafeBlockBuffer: sending CMBlockBuffer) { block = unsafeBlockBuffer }

    public struct BlockSource: Sendable {
        public var allocate: @Sendable (Int) -> UnsafeMutableRawBufferPointer
        public var deallocate: @Sendable (UnsafeMutableRawBufferPointer) -> Void

        public init(
            allocate: @escaping @Sendable (Int) -> UnsafeMutableRawBufferPointer,
            deallocate: @escaping @Sendable (UnsafeMutableRawBufferPointer) -> Void
        ) {
            self.allocate = allocate
            self.deallocate = deallocate
        }

        fileprivate func block(_ count: Int) -> CMBlockBuffer {
            let allocate = self.allocate
            let deallocate = self.deallocate
            return try! CMBlockBuffer(
                length: count,
                allocator: { allocate($0).baseAddress },
                deallocator: { start, size in deallocate(UnsafeMutableRawBufferPointer(start: start, count: size)) }
            )
        }
    }

    private static func zeroed(_ count: Int, _ source: BlockSource?) -> CMBlockBuffer {
        if count == 0 { return emptyBlock(1) }
        if let source = source { return source.block(count) }
        let made = try! CMBlockBuffer(length: count)
        CMBlockBufferAssureBlockMemory(made)
        CMBlockBufferFillDataBytes(with: 0, blockBuffer: made, offsetIntoDestination: 0, dataLength: count)
        return made
    }

    public init(count: Int = 0, blockSource: BlockSource? = nil) {
        block = Self.zeroed(count, blockSource)
    }

    public init(subBlockCapacity: Int, blockSource: BlockSource? = nil) {
        block = emptyBlock(subBlockCapacity)
    }

    public init(copying audioBuffers: UnsafePointer<AudioBufferList>, blockSource: BlockSource? = nil) {
        let list = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: audioBuffers))
        let total = list.reduce(0) { $0 + Int($1.mDataByteSize) }
        let made = Self.zeroed(total, blockSource)
        var offset = 0
        for buffer in list {
            write(made, UnsafeRawBufferPointer(start: buffer.mData, count: Int(buffer.mDataByteSize)), at: offset)
            offset += Int(buffer.mDataByteSize)
        }
        block = made
    }

    public func withUnsafeBlockBuffer<R: ~Copyable>(
        _ body: (CMBlockBuffer) throws -> sending R
    ) rethrows -> sending R {
        try body(block)
    }

    public var isEmpty: Bool { length(block) == 0 }

    public var count: Int { length(block) }

    public var isContiguous: Bool { contiguous(block, 0..<length(block)) != nil }

    public func isRangeContiguous(_ range: Range<Int>) -> Bool { contiguous(block, range) != nil }

    public func withContiguousStorageIfAvailable<R>(
        in range: Range<Int>? = nil, _ body: (UnsafeRawBufferPointer) throws -> sending R
    ) rethrows -> sending R? {
        guard let bytes = contiguous(block, range ?? 0..<length(block)) else { return nil }
        return try body(UnsafeRawBufferPointer(bytes))
    }

    public mutating func withContiguousMutableStorageIfAvailable<R>(
        in range: Range<Int>? = nil, _ body: (UnsafeMutableRawBufferPointer) throws -> sending R
    ) rethrows -> sending R? {
        guard let bytes = contiguous(block, range ?? 0..<length(block)) else { return nil }
        return try body(bytes)
    }

    public func withUnsafeBlockRegions<R>(
        _ body: ([CMReadOnlyDataBlockBuffer.BlockRegion]) throws -> sending R
    ) rethrows -> sending R {
        try body(runs(block).map {
            CMReadOnlyDataBlockBuffer.BlockRegion(block: block, startIndex: $0.offset, count: $0.bytes.count)
        })
    }

    public mutating func withUnsafeMutableBlockRegions<R>(
        _ body: ([BlockRegion]) throws -> sending R
    ) rethrows -> sending R {
        try body(runs(block).map { BlockRegion(block: block, startIndex: $0.offset, count: $0.bytes.count) })
    }

    public func copyBytes<R>(to destination: UnsafeMutableRawBufferPointer, from range: R)
    where R: RangeExpression, R.Bound == Int {
        let wanted = range.relative(to: 0..<length(block))
        guard let start = destination.baseAddress else { return }
        copy(block, wanted.prefix(destination.count), to: start)
    }

    public func copyBytes(to destination: UnsafeMutableRawBufferPointer) {
        copyBytes(to: destination, from: 0..<length(block))
    }

    public mutating func append(
        referenceOf other: consuming CMMutableDataBlockBuffer, range: Range<Int>? = nil, optimizeDepth: Bool = true
    ) {
        refer(block, to: other.block, range ?? 0..<length(other.block), optimizeDepth)
    }

    public static func += (lhs: inout CMMutableDataBlockBuffer, rhs: consuming CMMutableDataBlockBuffer) {
        lhs.append(referenceOf: rhs)
    }

    public mutating func extend(by count: Int) {
        if count <= 0 { return }
        let more = Self.zeroed(count, nil)
        refer(block, to: more, 0..<count, true)
    }

    public mutating func replaceSubrange(_ range: Range<Int>, with bytes: UnsafeRawBufferPointer) {
        if bytes.count == range.count {
            write(block, bytes, at: range.lowerBound)
            return
        }
        // A different length needs a new run of bytes.
        var whole = Data(count: length(block))
        whole.withUnsafeMutableBytes { if let start = $0.baseAddress { copy(block, 0..<$0.count, to: start) } }
        whole.replaceSubrange(range, with: bytes)
        let made = Self.zeroed(whole.count, nil)
        whole.withUnsafeBytes { write(made, $0, at: 0) }
        block = made
    }

    public mutating func replaceAll(with bytes: UnsafeRawBufferPointer) {
        replaceSubrange(0..<length(block), with: bytes)
    }

    public mutating func replaceSubrange(_ range: Range<Int>, with bytes: some DataProtocol) {
        Data(bytes).withUnsafeBytes { replaceSubrange(range, with: $0) }
    }

    public mutating func replaceAll(with bytes: some DataProtocol) {
        replaceSubrange(0..<length(block), with: bytes)
    }

    public mutating func replaceSubrange(_ range: Range<Int>, repeating byte: UInt8) {
        if range.isEmpty { return }
        CMBlockBufferFillDataBytes(
            with: CChar(bitPattern: byte), blockBuffer: block, offsetIntoDestination: range.lowerBound,
            dataLength: range.count
        )
    }

    public mutating func replaceAll(repeating byte: UInt8) {
        replaceSubrange(0..<length(block), repeating: byte)
    }
}

extension CMMutableDataBlockBuffer {
    public typealias Index = Int
    public typealias Indices = Range<Int>

    public var startIndex: Int { 0 }
    public var endIndex: Int { count }
    public var indices: Indices { 0..<count }

    public subscript(position: Int) -> UInt8 {
        get { byte(block, at: position) }
        set { withUnsafeBytes(of: newValue) { write(block, $0, at: position) } }
    }

    public struct BlockRegion: DataProtocol, ContiguousBytes, @unchecked Sendable {
        public typealias Index = CMMutableDataBlockBuffer.Index
        public typealias Indices = CMMutableDataBlockBuffer.Indices

        let block: CMBlockBuffer
        public let startIndex: Int
        private let length: Int

        init(block: CMBlockBuffer, startIndex: Int, count: Int) {
            self.block = block
            self.startIndex = startIndex
            length = count
        }

        public var endIndex: Int { startIndex + length }
        public var count: Int { length }

        public subscript(position: Index) -> UInt8 {
            get { byte(block, at: position) }
            nonmutating set { Swift.withUnsafeBytes(of: newValue) { write(block, $0, at: position) } }
        }

        public var regions: CollectionOfOne<BlockRegion> { CollectionOfOne(self) }

        public func withUnsafeBytes<ResultType>(
            _ body: (UnsafeRawBufferPointer) throws -> ResultType
        ) rethrows -> ResultType {
            guard let bytes = contiguous(block, startIndex..<startIndex + length) else {
                return try body(UnsafeRawBufferPointer(start: nil, count: 0))
            }
            return try body(UnsafeRawBufferPointer(bytes))
        }

        public func withUnsafeMutableBytes<ResultType>(
            _ body: (UnsafeMutableRawBufferPointer) throws -> ResultType
        ) rethrows -> ResultType {
            guard let bytes = contiguous(block, startIndex..<startIndex + length) else {
                return try body(UnsafeMutableRawBufferPointer(start: nil, count: 0))
            }
            return try body(bytes)
        }
    }
}

extension CMMutableDataBlockBuffer {
    public typealias Attachments = CVAttachmentAccess<CMBlockBufferAttachmentKeyDefinitions>

    public var attachments: Attachments {
        _read { yield Attachments(block) }
        _modify {
            var access = Attachments(block)
            yield &access
        }
    }
}

extension CMMutableDataBlockBuffer {
    public final class MemoryPool: @unchecked Sendable {
        private let pool: CMMemoryPool

        public init(ageOutDuration: TimeInterval = 0.5) {
            let options = [kCMMemoryPoolOption_AgeOutPeriod as String: ageOutDuration]
            pool = CMMemoryPoolCreate(options: options as CFDictionary)
        }

        public final func makeBlockBuffer(count: Int) -> CMMutableDataBlockBuffer {
            var made: CMBlockBuffer?
            CMBlockBufferCreateWithMemoryBlock(
                allocator: kCFAllocatorDefault, memoryBlock: nil, blockLength: count,
                blockAllocator: CMMemoryPoolGetAllocator(pool), customBlockSource: nil, offsetToData: 0,
                dataLength: count, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &made
            )
            return CMMutableDataBlockBuffer(unsafeBlockBuffer: made ?? CMMutableDataBlockBuffer.zeroed(count, nil))
        }

        public final func makeBlockBuffer(
            copying audioBuffers: UnsafePointer<AudioBufferList>
        ) -> CMMutableDataBlockBuffer {
            let list = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: audioBuffers))
            let made = makeBlockBuffer(count: list.reduce(0) { $0 + Int($1.mDataByteSize) })
            var offset = 0
            for buffer in list {
                let bytes = UnsafeRawBufferPointer(start: buffer.mData, count: Int(buffer.mDataByteSize))
                write(made.block, bytes, at: offset)
                offset += Int(buffer.mDataByteSize)
            }
            return made
        }

        public final func flush() { CMMemoryPoolFlush(pool) }
    }
}
