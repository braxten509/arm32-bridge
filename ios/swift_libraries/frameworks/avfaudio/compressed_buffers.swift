// A copy of a compressed sound buffer that nothing can change, and views of a buffer's bytes.
//
// Used by games that move encoded sound packets between tasks.
// Uses AVAudioCompressedBuffer for the storage.
//
// Main parts, in order: copying, the read-only buffer, and the mutable buffer's forms.

@_exported import AVFAudio
import Foundation

/// Copies the packets of one buffer into another that is large enough.
private func copyPackets(from source: AVAudioCompressedBuffer, into target: AVAudioCompressedBuffer) {
    target.byteLength = source.byteLength
    target.packetCount = source.packetCount
    memcpy(target.data, source.data, Int(source.byteLength))
    let count = Int(source.packetCount)
    if let from = source.packetDescriptions, let into = target.packetDescriptions {
        into.update(from: from, count: count)
    }
    if let from = source.__packetDependencies, let into = target.__packetDependencies {
        into.update(from: from, count: count)
    }
}

private func emptyBuffer(like source: AVAudioCompressedBuffer) -> (capacity: AVAudioPacketCount, size: Int) {
    let capacity = max(source.packetCount, 1)
    var size = source.maximumPacketSize
    if size <= 0 {
        size = (Int(source.byteCapacity) + Int(capacity) - 1) / Int(capacity)
    }
    return (capacity, max(size, 1))
}

public struct AVReadOnlyAudioCompressedBuffer: @unchecked Sendable {
    fileprivate let storage: AVAudioCompressedBuffer

    public init(copying buffer: AVAudioCompressedBuffer) {
        storage = AVAudioCompressedBuffer(copying: buffer)
    }

    @unsafe public init(unsafeRetaining buffer: sending AVAudioCompressedBuffer) {
        storage = buffer
    }

    public init(
        format: AVAudioFormat, packetCapacity: Int, maximumPacketSize: Int,
        initializingWith: (
            _ data: inout OutputSpan<UInt8>,
            _ packetDescriptions: inout OutputSpan<AudioStreamPacketDescription>
        ) throws -> (packetCount: Int, byteLength: Int)
    ) throws {
        let made = AVAudioCompressedBuffer(
            format: format, packetCapacity: AVAudioPacketCount(packetCapacity),
            maximumPacketSize: maximumPacketSize)
        let bytes = UnsafeMutableBufferPointer(
            start: made.data.assumingMemoryBound(to: UInt8.self), count: Int(made.byteCapacity))
        var data = unsafe OutputSpan(buffer: bytes, initializedCount: 0)
        let room = made.packetDescriptions == nil ? 0 : packetCapacity
        let described = UnsafeMutableBufferPointer(start: made.packetDescriptions, count: room)
        var descriptions = unsafe OutputSpan(buffer: described, initializedCount: 0)
        let written = try initializingWith(&data, &descriptions)
        _ = unsafe data.finalize(for: bytes)
        _ = unsafe descriptions.finalize(for: described)
        made.packetCount = AVAudioPacketCount(written.packetCount)
        made.byteLength = UInt32(written.byteLength)
        storage = made
    }

    public init(
        format: AVAudioFormat, packetCapacity: Int,
        initializingWith: (_ data: inout OutputSpan<UInt8>) throws -> Int
    ) throws {
        let made = AVAudioCompressedBuffer(format: format, packetCapacity: AVAudioPacketCount(packetCapacity))
        let bytes = UnsafeMutableBufferPointer(
            start: made.data.assumingMemoryBound(to: UInt8.self), count: Int(made.byteCapacity))
        var data = unsafe OutputSpan(buffer: bytes, initializedCount: 0)
        let packets = try initializingWith(&data)
        let length = unsafe data.finalize(for: bytes)
        made.packetCount = AVAudioPacketCount(packets)
        made.byteLength = UInt32(length)
        storage = made
    }

    public var format: AVAudioFormat { storage.format }
    public var packetCapacity: Int { Int(storage.packetCapacity) }
    public var packetCount: Int { Int(storage.packetCount) }
    public var maximumPacketSize: Int { storage.maximumPacketSize }
    public var byteCapacity: Int { Int(storage.byteCapacity) }
    public var byteLength: Int { Int(storage.byteLength) }

    #if $Lifetimes
    public var data: RawSpan {
        @_lifetime(borrow self)
        get {
            let span = unsafe RawSpan(_unsafeStart: storage.data, byteCount: byteLength)
            return unsafe _overrideLifetime(span, borrowing: self)
        }
    }

    public var packetDescriptions: Span<AudioStreamPacketDescription>? {
        @_lifetime(borrow self)
        get {
            guard let start = storage.packetDescriptions else { return nil }
            let span = unsafe Span(_unsafeStart: UnsafePointer(start), count: packetCount)
            return unsafe _overrideLifetime(span, borrowing: self)
        }
    }

    public var packetDependencies: Span<AudioStreamPacketDependencyDescription>? {
        @_lifetime(borrow self)
        get {
            guard let start = storage.__packetDependencies else { return nil }
            let span = unsafe Span(_unsafeStart: UnsafePointer(start), count: packetCount)
            return unsafe _overrideLifetime(span, borrowing: self)
        }
    }
    #endif
}

extension AVAudioCompressedBuffer {
    public var packetDependencies: [AudioStreamPacketDependencyDescription]? {
        __packetDependencies.map { Array(UnsafeBufferPointer(start: $0, count: Int(packetCount))) }
    }

    public convenience init(copying readOnlyBuffer: AVReadOnlyAudioCompressedBuffer) {
        self.init(copying: readOnlyBuffer.storage)
    }

    public convenience init(copying source: AVAudioCompressedBuffer) {
        let room = emptyBuffer(like: source)
        self.init(format: source.format, packetCapacity: room.capacity, maximumPacketSize: room.size)
        copyPackets(from: source, into: self)
    }

    #if $Lifetimes
    @unsafe public var dataSpan: RawSpan {
        @_lifetime(borrow self)
        get {
            let span = unsafe RawSpan(_unsafeStart: data, byteCount: Int(byteLength))
            return unsafe _overrideLifetime(span, borrowing: self)
        }
    }

    @unsafe public var mutableDataSpan: MutableRawSpan {
        @_lifetime(borrow self)
        get {
            let span = unsafe MutableRawSpan(_unsafeStart: data, byteCount: Int(byteCapacity))
            return unsafe _overrideLifetime(span, borrowing: self)
        }
    }

    @unsafe public var packetDescriptionsSpan: Span<AudioStreamPacketDescription>? {
        @_lifetime(borrow self)
        get {
            guard let start = packetDescriptions else { return nil }
            let span = unsafe Span(_unsafeStart: UnsafePointer(start), count: Int(packetCount))
            return unsafe _overrideLifetime(span, borrowing: self)
        }
    }

    @unsafe public var mutablePacketDescriptionsSpan: MutableSpan<AudioStreamPacketDescription>? {
        @_lifetime(borrow self)
        get {
            guard let start = packetDescriptions else { return nil }
            let span = unsafe MutableSpan(_unsafeStart: start, count: Int(packetCapacity))
            return unsafe _overrideLifetime(span, borrowing: self)
        }
    }

    @unsafe public var packetDependencySpan: Span<AudioStreamPacketDependencyDescription>? {
        @_lifetime(borrow self)
        get {
            guard let start = __packetDependencies else { return nil }
            let span = unsafe Span(_unsafeStart: UnsafePointer(start), count: Int(packetCount))
            return unsafe _overrideLifetime(span, borrowing: self)
        }
    }

    @unsafe public var mutablePacketDependencySpan: MutableSpan<AudioStreamPacketDependencyDescription>? {
        @_lifetime(borrow self)
        get {
            guard let start = __packetDependencies else { return nil }
            let span = unsafe MutableSpan(_unsafeStart: start, count: Int(packetCapacity))
            return unsafe _overrideLifetime(span, borrowing: self)
        }
    }
    #endif
}
