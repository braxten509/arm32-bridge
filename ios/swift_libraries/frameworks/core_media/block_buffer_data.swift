// Reading and writing the bytes of a block buffer.
//
// Used by games that look into or fill media bytes.
// Uses CoreMedia's block buffer calls.
//
// Main parts, in order: joining into one piece, pointers to the bytes, copying, facts.

import Foundation
@_exported import CoreMedia

extension CMBlockBufferProtocol {
    public func makeContiguous(
        allocator: CFAllocator? = kCFAllocatorDefault, flags: CMBlockBuffer.Flags = []
    ) throws -> CMBlockBuffer {
        var result: CMBlockBuffer?
        try checkMediaStatus(CMBlockBufferCreateContiguous(
            allocator: kCFAllocatorDefault, sourceBuffer: owner, blockAllocator: allocator,
            customBlockSource: nil, offsetToData: startIndex, dataLength: endIndex - startIndex,
            flags: flags.rawValue, blockBufferOut: &result))
        return result!
    }

    public func makeContiguous(
        allocator: @escaping CMBlockBuffer.CustomBlockAllocator,
        deallocator: @escaping CMBlockBuffer.CustomBlockDeallocator, flags: CMBlockBuffer.Flags = []
    ) throws -> CMBlockBuffer {
        let length = endIndex - startIndex
        guard let memory = allocator(length) else { throw CMBlockBuffer.Error.blockAllocationFailed }
        let bytes = UnsafeMutableRawBufferPointer(start: memory, count: length)
        try copyDataBytes(to: bytes)
        return try CMBlockBuffer(buffer: bytes, deallocator: deallocator, flags: flags)
    }

    public func withContiguousStorage<R>(_ body: (UnsafeRawBufferPointer) throws -> R) throws -> R {
        let length = endIndex - startIndex
        var found = 0
        var pointer: UnsafeMutablePointer<CChar>?
        try checkMediaStatus(CMBlockBufferGetDataPointer(
            owner, atOffset: startIndex, lengthAtOffsetOut: &found, totalLengthOut: nil, dataPointerOut: &pointer))
        guard found >= length, let start = pointer else { throw CMBlockBuffer.Error.badLengthParameter }
        return try withExtendedLifetime(owner) {
            try body(UnsafeRawBufferPointer(start: start, count: length))
        }
    }

    public func dataBytes() throws -> Data {
        var data = Data(count: endIndex - startIndex)
        try data.withUnsafeMutableBytes { try copyDataBytes(to: $0) }
        return data
    }

    public func copyDataBytes(to destination: UnsafeMutableRawBufferPointer) throws {
        let length = endIndex - startIndex
        guard destination.count >= length else { throw CMBlockBuffer.Error.insufficientSpace }
        if length == 0 { return }
        try checkMediaStatus(CMBlockBufferCopyDataBytes(
            owner, atOffset: startIndex, dataLength: length, destination: destination.baseAddress!))
    }

    public func replaceDataBytes(with sourceBytes: UnsafeRawBufferPointer) throws {
        guard sourceBytes.count <= endIndex - startIndex else { throw CMBlockBuffer.Error.badLengthParameter }
        if sourceBytes.isEmpty { return }
        try checkMediaStatus(CMBlockBufferReplaceDataBytes(
            with: sourceBytes.baseAddress!, blockBuffer: owner, offsetIntoDestination: startIndex,
            dataLength: sourceBytes.count))
    }

    public func fillDataBytes(with fillByte: UInt8) throws {
        try checkMediaStatus(CMBlockBufferFillDataBytes(
            with: CChar(bitPattern: fillByte), blockBuffer: owner, offsetIntoDestination: startIndex,
            dataLength: endIndex - startIndex))
    }

    public var dataLength: Int { endIndex - startIndex }

    public var isContiguous: Bool {
        CMBlockBufferIsRangeContiguous(owner, atOffset: startIndex, length: endIndex - startIndex)
    }
}

extension CMBlockBuffer {
    public func withUnsafeMutableBytes<R>(
        atOffset offset: Int = 0, _ body: (UnsafeMutableRawBufferPointer) throws -> R
    ) throws -> R {
        var found = 0
        var pointer: UnsafeMutablePointer<CChar>?
        try checkMediaStatus(CMBlockBufferGetDataPointer(
            self, atOffset: offset, lengthAtOffsetOut: &found, totalLengthOut: nil, dataPointerOut: &pointer))
        guard let start = pointer else { throw Error.badPointerParameter }
        return try withExtendedLifetime(self) {
            try body(UnsafeMutableRawBufferPointer(start: start, count: found))
        }
    }
}
