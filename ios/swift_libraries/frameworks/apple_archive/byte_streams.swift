// Reads and writes bytes through files, pipes, compression and the game's own objects.
//
// Used by games that read or write Apple archives.
// Uses the C byte stream calls.
//
// Main parts, in order: the protocol, the stream, its makers, custom streams, and scoped use.

import Darwin
import System

public protocol ArchiveByteStreamProtocol {
    func read(into buffer: UnsafeMutableRawBufferPointer) throws -> Int
    func read(into buffer: UnsafeMutableRawBufferPointer, atOffset offset: Int64) throws -> Int
    func write(from buffer: UnsafeRawBufferPointer) throws -> Int
    func write(from buffer: UnsafeRawBufferPointer, atOffset offset: Int64) throws -> Int
    func seek(toOffset offset: Int64, relativeTo origin: FileDescriptor.SeekOrigin) throws -> Int64
    func cancel()
    func close() throws
}

public class ArchiveByteStream: _AAOptionalObjectWrapper<_AAByteStreamTraits>, ArchiveByteStreamProtocol {
    override public init(object aaObject: AAType?, owned aaObjectOwned: Bool) {
        super.init(object: aaObject, owned: aaObjectOwned)
    }

    func opened() throws -> OpaquePointer {
        guard let object else { throw ArchiveError.ioError }
        return object
    }

    private func checked(_ count: Int) throws -> Int {
        if count < 0 { throw ArchiveError.ioError }
        return count
    }

    public func read(into buffer: UnsafeMutableRawBufferPointer) throws -> Int {
        try checked(aaRead(try opened(), buffer.baseAddress, buffer.count))
    }

    public func read(into buffer: UnsafeMutableRawBufferPointer, atOffset offset: Int64) throws -> Int {
        try checked(aaReadAt(try opened(), buffer.baseAddress, buffer.count, offset))
    }

    public func write(from buffer: UnsafeRawBufferPointer) throws -> Int {
        try checked(aaWrite(try opened(), buffer.baseAddress, buffer.count))
    }

    public func write(from buffer: UnsafeRawBufferPointer, atOffset offset: Int64) throws -> Int {
        try checked(aaWriteAt(try opened(), buffer.baseAddress, buffer.count, offset))
    }

    public func seek(toOffset offset: Int64, relativeTo origin: FileDescriptor.SeekOrigin) throws -> Int64 {
        let position = aaSeek(try opened(), offset, origin.rawValue)
        if position < 0 { throw ArchiveError.ioError }
        return position
    }

    public func cancel() {
        if let object { aaCancel(object) }
    }

    public func close() throws {
        guard let stream = object else { return }
        object = nil
        if aaClose(stream) < 0 { throw ArchiveError.ioError }
    }
}

private func wrapped(_ object: OpaquePointer?) -> ArchiveByteStream? {
    object.map { ArchiveByteStream(object: $0, owned: true) }
}

extension ArchiveByteStream {
    public static func fileStream(
        path: FilePath, mode: FileDescriptor.AccessMode, options: FileDescriptor.OpenOptions,
        permissions: FilePermissions
    ) -> ArchiveByteStream? {
        wrapped(aaFileStream(path.string, mode.rawValue | options.rawValue, UInt16(permissions.rawValue)))
    }

    public static func fileStream(fd: FileDescriptor, automaticClose: Bool = true) -> ArchiveByteStream? {
        wrapped(aaDescriptorStream(fd.rawValue, automaticClose ? 1 : 0))
    }

    public static func temporaryFileStream() -> ArchiveByteStream? { wrapped(aaTemporaryStream()) }

    public static func compressionStream(
        using compressionAlgorithm: ArchiveCompression, writingTo compressedStream: ArchiveByteStream,
        blockSize: Int = (1<<20), flags: ArchiveFlags = [], threadCount: Int = 0
    ) -> ArchiveByteStream? {
        guard let target = compressedStream.object else { return nil }
        return wrapped(aaCompressionStream(
            target, compressionAlgorithm.rawValue, blockSize, flags.rawValue, Int32(threadCount)))
    }

    public static func compressionStream(
        appendingTo compressedStream: ArchiveByteStream, flags: ArchiveFlags = [], threadCount: Int = 0
    ) -> ArchiveByteStream? {
        guard let target = compressedStream.object else { return nil }
        return wrapped(aaAppendingStream(target, flags.rawValue, Int32(threadCount)))
    }

    public static func decompressionStream(
        readingFrom compressedStream: ArchiveByteStream, flags: ArchiveFlags = [], threadCount: Int = 0
    ) -> ArchiveByteStream? {
        guard let source = compressedStream.object else { return nil }
        return wrapped(aaDecompressionStream(source, flags.rawValue, Int32(threadCount)))
    }

    public static func randomAccessDecompressionStream(
        readingFrom compressedStream: ArchiveByteStream, allocationLimit: Int = Int.max,
        flags: ArchiveFlags = [], threadCount: Int = 0
    ) -> ArchiveByteStream? {
        guard let source = compressedStream.object else { return nil }
        return wrapped(aaRandomAccessStream(source, allocationLimit, flags.rawValue, Int32(threadCount)))
    }

    public static func sharedBufferPipe(
        capacity: Int
    ) -> (output: ArchiveByteStream, input: ArchiveByteStream)? {
        var output: OpaquePointer?
        var input: OpaquePointer?
        guard aaPipe(&output, &input, capacity) == 0, let writer = wrapped(output), let reader = wrapped(input)
        else { return nil }
        return (writer, reader)
    }

    public static func process(
        readingFrom input: ArchiveByteStream, writingTo output: ArchiveByteStream
    ) throws -> Int64 {
        var chunk = [UInt8](repeating: 0, count: 1 << 16)
        var total: Int64 = 0
        while true {
            let count = try chunk.withUnsafeMutableBytes { try input.read(into: $0) }
            if count == 0 { return total }
            var sent = 0
            while sent < count {
                let written = try chunk.withUnsafeBytes { bytes in
                    try output.write(from: UnsafeRawBufferPointer(rebasing: bytes[sent..<count]))
                }
                if written == 0 { throw ArchiveError.ioError }
                sent += written
            }
            total += Int64(count)
        }
    }
}

private final class ByteStreamBox {
    let stream: any ArchiveByteStreamProtocol
    init(_ stream: any ArchiveByteStreamProtocol) { self.stream = stream }

    static func of(_ context: UnsafeMutableRawPointer?) -> any ArchiveByteStreamProtocol {
        Unmanaged<ByteStreamBox>.fromOpaque(context!).takeUnretainedValue().stream
    }
}

extension ArchiveByteStream {
    public static func customStream<C: AnyObject & ArchiveByteStreamProtocol>(
        instance: C
    ) -> ArchiveByteStream? {
        customStream(calling: instance)
    }

    // C callbacks cannot be made inside a generic function, so they are set up here.
    private static func customStream(calling instance: any ArchiveByteStreamProtocol) -> ArchiveByteStream? {
        guard let stream = aaCustomStream() else { return nil }
        aaSetData(stream, Unmanaged.passRetained(ByteStreamBox(instance)).toOpaque())
        aaSetClose(stream) { context in
            guard let context else { return 0 }
            let box = Unmanaged<ByteStreamBox>.fromOpaque(context)
            defer { box.release() }
            return (try? box.takeUnretainedValue().stream.close()) == nil ? -1 : 0
        }
        aaSetCancel(stream) { ByteStreamBox.of($0).cancel() }
        aaSetRead(stream) { context, buffer, count in
            (try? ByteStreamBox.of(context).read(
                into: UnsafeMutableRawBufferPointer(start: buffer, count: count))) ?? -1
        }
        aaSetWrite(stream) { context, buffer, count in
            (try? ByteStreamBox.of(context).write(from: UnsafeRawBufferPointer(start: buffer, count: count))) ?? -1
        }
        aaSetReadAt(stream) { context, buffer, count, offset in
            (try? ByteStreamBox.of(context).read(
                into: UnsafeMutableRawBufferPointer(start: buffer, count: count), atOffset: offset)) ?? -1
        }
        aaSetWriteAt(stream) { context, buffer, count, offset in
            (try? ByteStreamBox.of(context).write(
                from: UnsafeRawBufferPointer(start: buffer, count: count), atOffset: offset)) ?? -1
        }
        aaSetSeek(stream) { context, offset, origin in
            (try? ByteStreamBox.of(context).seek(
                toOffset: offset, relativeTo: FileDescriptor.SeekOrigin(rawValue: origin))) ?? -1
        }
        return wrapped(stream)
    }

    // Closes the stream after the body, keeping the body's error over the closing one.
    private static func using<E>(
        _ stream: ArchiveByteStream?, _ body: (ArchiveByteStream) throws -> E
    ) throws -> E {
        guard let stream else { throw ArchiveError.ioError }
        let result: E
        do {
            result = try body(stream)
        } catch {
            stream.cancel()
            try? stream.close()
            throw error
        }
        try stream.close()
        return result
    }

    public static func withFileStream<E>(
        path: FilePath, mode: FileDescriptor.AccessMode, options: FileDescriptor.OpenOptions,
        permissions: FilePermissions, _ body: (ArchiveByteStream) throws -> E
    ) throws -> E {
        try using(fileStream(path: path, mode: mode, options: options, permissions: permissions), body)
    }

    public static func withFileStream<E>(
        fd: FileDescriptor, automaticClose: Bool = true, _ body: (ArchiveByteStream) throws -> E
    ) throws -> E {
        try using(fileStream(fd: fd, automaticClose: automaticClose), body)
    }

    public static func withTemporaryFileStream<E>(_ body: (ArchiveByteStream) throws -> E) throws -> E {
        try using(temporaryFileStream(), body)
    }

    public static func withCompressionStream<E>(
        using compressionAlgorithm: ArchiveCompression, writingTo compressedStream: ArchiveByteStream,
        blockSize: Int = (1<<20), flags: ArchiveFlags = [], threadCount: Int = 0,
        _ body: (ArchiveByteStream) throws -> E
    ) throws -> E {
        let stream = compressionStream(
            using: compressionAlgorithm, writingTo: compressedStream, blockSize: blockSize,
            flags: flags, threadCount: threadCount)
        return try using(stream, body)
    }

    public static func withCompressionStream<E>(
        appendingTo compressedStream: ArchiveByteStream, flags: ArchiveFlags = [], threadCount: Int = 0,
        _ body: (ArchiveByteStream) throws -> E
    ) throws -> E {
        let stream = compressionStream(appendingTo: compressedStream, flags: flags, threadCount: threadCount)
        return try using(stream, body)
    }

    public static func withDecompressionStream<E>(
        readingFrom compressedStream: ArchiveByteStream, flags: ArchiveFlags = [], threadCount: Int = 0,
        _ body: (ArchiveByteStream) throws -> E
    ) throws -> E {
        let stream = decompressionStream(readingFrom: compressedStream, flags: flags, threadCount: threadCount)
        return try using(stream, body)
    }

    public static func withRandomAccessDecompressionStream<E>(
        readingFrom compressedStream: ArchiveByteStream, allocationLimit: Int = Int.max,
        flags: ArchiveFlags = [], threadCount: Int = 0, _ body: (ArchiveByteStream) throws -> E
    ) throws -> E {
        let stream = randomAccessDecompressionStream(
            readingFrom: compressedStream, allocationLimit: allocationLimit, flags: flags,
            threadCount: threadCount)
        return try using(stream, body)
    }

    public static func withStream<C: AnyObject & ArchiveByteStreamProtocol, E>(
        wrapping instance: C, _ body: (ArchiveByteStream) throws -> E
    ) throws -> E {
        try using(customStream(instance: instance), body)
    }
}
