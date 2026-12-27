// Reads and writes archive entries: headers followed by their blobs.
//
// Used by games that pack, unpack or convert Apple archives.
// Uses the C archive stream calls.
//
// Main parts, in order: the protocol, the stream, its makers, custom streams, and scoped use.

import System

public protocol ArchiveStreamProtocol {
    func writeHeader(_ header: ArchiveHeader) throws
    func writeBlob(key: ArchiveHeader.FieldKey, from buffer: UnsafeRawBufferPointer) throws
    func readHeader() throws -> ArchiveHeader?
    func readBlob(key: ArchiveHeader.FieldKey, into buffer: UnsafeMutableRawBufferPointer) throws
    func cancel()
    func close() throws
}

public class ArchiveStream: _AAOptionalObjectWrapperWithFilter<_AAArchiveStreamTraits>, ArchiveStreamProtocol {
    override public init(
        object aaObject: AAType?, owned aaObjectOwned: Bool,
        messageProc filter: ArchiveHeader._EntryFilterWrapper? = nil
    ) {
        super.init(object: aaObject, owned: aaObjectOwned, messageProc: filter)
    }

    private func opened() throws -> OpaquePointer {
        guard let object else { throw ArchiveError.ioError }
        return object
    }

    public func writeHeader(_ header: ArchiveHeader) throws {
        if aaWriteHeader(try opened(), header.object) < 0 { throw ArchiveError.ioError }
    }

    public func writeBlob(key: ArchiveHeader.FieldKey, from buffer: UnsafeRawBufferPointer) throws {
        if aaWriteBlob(try opened(), key.code, buffer.baseAddress, buffer.count) < 0 { throw ArchiveError.ioError }
    }

    public func readHeader() throws -> ArchiveHeader? {
        var header: OpaquePointer?
        let status = aaReadHeader(try opened(), &header)
        if status < 0 { throw ArchiveError.ioError }
        guard status > 0, let header else { return nil }
        return ArchiveHeader(header: header, owned: true)
    }

    public func readBlob(key: ArchiveHeader.FieldKey, into buffer: UnsafeMutableRawBufferPointer) throws {
        if aaReadBlob(try opened(), key.code, buffer.baseAddress, buffer.count) < 0 { throw ArchiveError.ioError }
    }

    public func cancel() {
        if let object { aaCancelArchive(object) }
    }

    public func close() throws {
        guard let stream = object else { return }
        object = nil
        if aaCloseArchive(stream) < 0 { throw ArchiveError.ioError }
    }
}

// Opens a stream with the filter boxed for the C side.
private func filtered(
    _ filter: ArchiveHeader.EntryFilter?,
    _ open: (UnsafeMutableRawPointer?, MessageCallback?) -> OpaquePointer?
) -> ArchiveStream? {
    let wrapper = filter.map { ArchiveHeader._EntryFilterWrapper($0) }
    guard let object = open(wrapper?.context, wrapper == nil ? nil : entryFilterCallback) else { return nil }
    return ArchiveStream(object: object, owned: true, messageProc: wrapper)
}

extension ArchiveStream {
    public func writeDirectoryContents(
        archiveFrom directory: FilePath, path: FilePath? = nil, keySet: ArchiveHeader.FieldKeySet,
        selectUsing filter: ArchiveHeader.EntryFilter? = nil, flags: ArchiveFlags = [], threadCount: Int = 0
    ) throws {
        let stream = try opened()
        let wrapper = filter.map { ArchiveHeader._EntryFilterWrapper($0) }
        let callback: MessageCallback? = wrapper == nil ? nil : entryFilterCallback
        let list: OpaquePointer?
        if let path {
            list = aaPathList(
                directory.string, path.string, wrapper?.context, callback, flags.rawValue, Int32(threadCount))
        } else {
            list = aaPathList(
                directory.string, nil, wrapper?.context, callback, flags.rawValue, Int32(threadCount))
        }
        guard let list else { throw ArchiveError.ioError }
        defer { aaDestroyPathList(list) }
        let status = withExtendedLifetime(wrapper) {
            aaWritePathList(
                stream, list, keySet.object, directory.string, wrapper?.context, callback, flags.rawValue,
                Int32(threadCount))
        }
        if status < 0 { throw ArchiveError.ioError }
    }

    public static func process(
        readingFrom input: ArchiveStream, writingTo output: ArchiveStream,
        selectUsing filter: ArchiveHeader.EntryFilter? = nil, flags: ArchiveFlags = [], threadCount: Int = 0
    ) throws -> Int {
        let source = try input.opened()
        let target = try output.opened()
        let wrapper = filter.map { ArchiveHeader._EntryFilterWrapper($0) }
        let count = withExtendedLifetime(wrapper) {
            aaProcess(
                source, target, wrapper?.context, wrapper == nil ? nil : entryFilterCallback, flags.rawValue,
                Int32(threadCount))
        }
        if count < 0 { throw ArchiveError.ioError }
        return count
    }

    public static func encodeStream(
        writingTo stream: ArchiveByteStream, selectUsing filter: ArchiveHeader.EntryFilter? = nil,
        flags: ArchiveFlags = [], threadCount: Int = 0
    ) -> ArchiveStream? {
        guard let target = stream.object else { return nil }
        return filtered(filter) { aaEncodeStream(target, $0, $1, flags.rawValue, Int32(threadCount)) }
    }

    public static func decodeStream(
        readingFrom stream: ArchiveByteStream, selectUsing filter: ArchiveHeader.EntryFilter? = nil,
        flags: ArchiveFlags = [], threadCount: Int = 0
    ) -> ArchiveStream? {
        guard let source = stream.object else { return nil }
        return filtered(filter) { aaDecodeStream(source, $0, $1, flags.rawValue, Int32(threadCount)) }
    }

    public static func extractStream(
        extractingTo directory: FilePath, selectUsing filter: ArchiveHeader.EntryFilter? = nil,
        flags: ArchiveFlags = [], threadCount: Int = 0
    ) -> ArchiveStream? {
        filtered(filter) { aaExtractStream(directory.string, $0, $1, flags.rawValue, Int32(threadCount)) }
    }

    public static func convertStream(
        writingTo stream: ArchiveStream, insertKeySet: ArchiveHeader.FieldKeySet,
        removeKeySet: ArchiveHeader.FieldKeySet, selectUsing filter: ArchiveHeader.EntryFilter? = nil,
        flags: ArchiveFlags = [], threadCount: Int = 0
    ) -> ArchiveStream? {
        guard let target = stream.object else { return nil }
        return filtered(filter) {
            aaConvertStream(
                target, insertKeySet.object, removeKeySet.object, $0, $1, flags.rawValue, Int32(threadCount))
        }
    }
}

private final class ArchiveStreamBox {
    let stream: any ArchiveStreamProtocol
    init(_ stream: any ArchiveStreamProtocol) { self.stream = stream }

    static func of(_ context: UnsafeMutableRawPointer?) -> any ArchiveStreamProtocol {
        Unmanaged<ArchiveStreamBox>.fromOpaque(context!).takeUnretainedValue().stream
    }
}

extension ArchiveStream {
    public static func customStream<C: AnyObject & ArchiveStreamProtocol>(instance: C) -> ArchiveStream? {
        customStream(calling: instance)
    }

    // C callbacks cannot be made inside a generic function, so they are set up here.
    private static func customStream(calling instance: any ArchiveStreamProtocol) -> ArchiveStream? {
        guard let stream = aaCustomArchiveStream() else { return nil }
        aaSetArchiveData(stream, Unmanaged.passRetained(ArchiveStreamBox(instance)).toOpaque())
        aaSetArchiveClose(stream) { context in
            guard let context else { return 0 }
            let box = Unmanaged<ArchiveStreamBox>.fromOpaque(context)
            defer { box.release() }
            return (try? box.takeUnretainedValue().stream.close()) == nil ? -1 : 0
        }
        aaSetArchiveCancel(stream) { ArchiveStreamBox.of($0).cancel() }
        aaSetWriteHeader(stream) { context, header in
            guard let header else { return -1 }
            let value = ArchiveHeader(header: header, owned: false)
            return (try? ArchiveStreamBox.of(context).writeHeader(value)) == nil ? -1 : 0
        }
        aaSetWriteBlob(stream) { context, key, buffer, count in
            let bytes = UnsafeRawBufferPointer(start: buffer, count: count)
            let name = ArchiveHeader.FieldKey(code: key)
            return (try? ArchiveStreamBox.of(context).writeBlob(key: name, from: bytes)) == nil ? -1 : 0
        }
        aaSetReadHeader(stream) { context, result in
            do {
                guard let header = try ArchiveStreamBox.of(context).readHeader() else { return 0 }
                // The C side owns what it is given, so it gets its own copy.
                result?.pointee = aaCloneHeader(header.object)
                return 1
            } catch {
                return -1
            }
        }
        aaSetReadBlob(stream) { context, key, buffer, count in
            let bytes = UnsafeMutableRawBufferPointer(start: buffer, count: count)
            let name = ArchiveHeader.FieldKey(code: key)
            return (try? ArchiveStreamBox.of(context).readBlob(key: name, into: bytes)) == nil ? -1 : 0
        }
        return ArchiveStream(object: stream, owned: true)
    }

    private static func using<E>(_ stream: ArchiveStream?, _ body: (ArchiveStream) throws -> E) throws -> E {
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

    public static func withEncodeStream<E>(
        writingTo stream: ArchiveByteStream, selectUsing filter: ArchiveHeader.EntryFilter? = nil,
        flags: ArchiveFlags = [], threadCount: Int = 0, _ body: (ArchiveStream) throws -> E
    ) throws -> E {
        try using(encodeStream(
            writingTo: stream, selectUsing: filter, flags: flags, threadCount: threadCount), body)
    }

    public static func withDecodeStream<E>(
        readingFrom stream: ArchiveByteStream, selectUsing filter: ArchiveHeader.EntryFilter? = nil,
        flags: ArchiveFlags = [], threadCount: Int = 0, _ body: (ArchiveStream) throws -> E
    ) throws -> E {
        try using(decodeStream(
            readingFrom: stream, selectUsing: filter, flags: flags, threadCount: threadCount), body)
    }

    public static func withExtractStream<E>(
        extractingTo directory: FilePath, selectUsing filter: ArchiveHeader.EntryFilter? = nil,
        flags: ArchiveFlags = [], threadCount: Int = 0, _ body: (ArchiveStream) throws -> E
    ) throws -> E {
        try using(extractStream(
            extractingTo: directory, selectUsing: filter, flags: flags, threadCount: threadCount), body)
    }

    public static func withConvertStream<E>(
        writingTo stream: ArchiveStream, insertKeySet: ArchiveHeader.FieldKeySet,
        removeKeySet: ArchiveHeader.FieldKeySet, selectUsing filter: ArchiveHeader.EntryFilter? = nil,
        flags: ArchiveFlags = [], threadCount: Int = 0, _ body: (ArchiveStream) throws -> E
    ) throws -> E {
        let converting = convertStream(
            writingTo: stream, insertKeySet: insertKeySet, removeKeySet: removeKeySet, selectUsing: filter,
            flags: flags, threadCount: threadCount)
        return try using(converting, body)
    }

    public static func withStream<C: AnyObject & ArchiveStreamProtocol, E>(
        wrapping instance: C, _ body: (ArchiveStream) throws -> E
    ) throws -> E {
        try using(customStream(instance: instance), body)
    }
}
