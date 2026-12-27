// Compresses or decompresses data in pieces sized by the caller.
//
// Used by games that read or write compressed streams.
// Uses the C compression stream and Foundation data buffers.
//
// Main parts, in order: choices, stream lifetime, output filter, and input filter.

@_exported import Compression
import Foundation

public enum Algorithm: CaseIterable, RawRepresentable, Hashable {
    case lzfse, zlib, lz4, lzma, lzbitmap, brotli

    public var rawValue: compression_algorithm {
        switch self {
        case .lzfse: return COMPRESSION_LZFSE
        case .zlib: return COMPRESSION_ZLIB
        case .lz4: return COMPRESSION_LZ4
        case .lzma: return COMPRESSION_LZMA
        case .lzbitmap: return COMPRESSION_LZBITMAP
        case .brotli: return COMPRESSION_BROTLI
        }
    }

    public init?(rawValue: compression_algorithm) {
        guard let algorithm = Self.allCases.first(where: { $0.rawValue == rawValue }) else { return nil }
        self = algorithm
    }
}

public enum FilterOperation: RawRepresentable, Hashable {
    case compress, decompress

    public var rawValue: compression_stream_operation {
        switch self {
        case .compress: return COMPRESSION_STREAM_ENCODE
        case .decompress: return COMPRESSION_STREAM_DECODE
        }
    }

    public init?(rawValue: compression_stream_operation) {
        switch rawValue {
        case COMPRESSION_STREAM_ENCODE: self = .compress
        case COMPRESSION_STREAM_DECODE: self = .decompress
        default: return nil
        }
    }
}

public enum FilterError: Error, Hashable {
    case invalidState, invalidData
}

private final class FilterStream {
    private let stream: UnsafeMutablePointer<compression_stream>
    private let buffer: UnsafeMutablePointer<UInt8>
    let capacity: Int
    private(set) var ended = false

    init(_ operation: FilterOperation, algorithm: Algorithm, capacity: Int) throws {
        guard capacity > 0 else { throw FilterError.invalidState }
        let stream = UnsafeMutablePointer<compression_stream>.allocate(capacity: 1)
        guard compression_stream_init(stream, operation.rawValue, algorithm.rawValue) == COMPRESSION_STATUS_OK else {
            stream.deallocate()
            throw FilterError.invalidState
        }
        self.stream = stream
        self.capacity = capacity
        buffer = .allocate(capacity: capacity)
    }

    deinit {
        compression_stream_destroy(stream)
        stream.deallocate()
        buffer.deallocate()
    }

    func process(
        _ data: Data, from offset: Int, limit: Int, final: Bool
    ) throws -> (consumed: Int, output: Data) {
        let limit = min(limit, capacity)
        let supplied = data.count - offset
        let status = data.withUnsafeBytes { (source: UnsafeRawBufferPointer) in
            stream.pointee.src_ptr = source.bindMemory(to: UInt8.self).baseAddress.map { $0 + offset }
                ?? UnsafePointer(buffer)
            stream.pointee.src_size = supplied
            stream.pointee.dst_ptr = buffer
            stream.pointee.dst_size = limit
            return compression_stream_process(stream, final ? Int32(COMPRESSION_STREAM_FINALIZE.rawValue) : 0)
        }

        switch status {
        case COMPRESSION_STATUS_END: ended = true
        case COMPRESSION_STATUS_OK: break
        default: throw FilterError.invalidData
        }
        return (supplied - stream.pointee.src_size, Data(bytes: buffer, count: limit - stream.pointee.dst_size))
    }
}

public class OutputFilter {
    private let stream: FilterStream
    private let writeChunk: (Data?) throws -> Void
    private var busy = false
    private var closed = false
    private var failed = false

    public init(
        _ operation: FilterOperation, using algorithm: Algorithm, bufferCapacity: Int = 65536,
        writingTo writeFunc: @escaping (Data?) throws -> Void
    ) throws {
        stream = try FilterStream(operation, algorithm: algorithm, capacity: bufferCapacity)
        writeChunk = writeFunc
    }

    public func write<Bytes: DataProtocol>(_ data: Bytes?) throws {
        guard let data else {
            try finalize()
            return
        }
        guard !closed, !failed, !busy else { throw FilterError.invalidState }
        for region in data.regions where !region.isEmpty {
            guard !stream.ended else { throw FilterError.invalidState }
            try send(Data(region), final: false)
        }
    }

    public func finalize() throws {
        guard !failed, !busy else { throw FilterError.invalidState }
        if closed { return }
        if !stream.ended { try send(Data(), final: true) }
        closed = true
        try writeChunk(nil)
    }

    private func send(_ data: Data, final: Bool) throws {
        busy = true
        defer { busy = false }
        var offset = 0
        do {
            repeat {
                let part = try stream.process(data, from: offset, limit: stream.capacity, final: final)
                offset += part.consumed
                if !part.output.isEmpty { try writeChunk(part.output) }
                if stream.ended {
                    guard offset == data.count else { throw FilterError.invalidData }
                    return
                }
                if !final, offset == data.count, part.output.count < stream.capacity { return }
                guard part.consumed > 0 || !part.output.isEmpty else { throw FilterError.invalidData }
            } while true
        } catch {
            failed = true
            throw error
        }
    }
}

public class InputFilter<Bytes: DataProtocol> {
    private let stream: FilterStream
    private let readChunk: (Int) throws -> Bytes?
    private var pending = Data()
    private var offset = 0
    private var reachedEnd = false
    private var busy = false
    private var failed = false

    public init(
        _ operation: FilterOperation, using algorithm: Algorithm, bufferCapacity: Int = 65536,
        readingFrom readFunc: @escaping (Int) throws -> Bytes?
    ) throws {
        stream = try FilterStream(operation, algorithm: algorithm, capacity: bufferCapacity)
        readChunk = readFunc
    }

    public func readData(ofLength count: Int) throws -> Data? {
        guard count >= 0, !failed, !busy else { throw FilterError.invalidState }
        if stream.ended { return nil }
        if count == 0 { return Data() }
        busy = true
        defer { busy = false }
        var output = Data()
        do {
            while output.count < count && !stream.ended {
                if offset == pending.count && !reachedEnd {
                    pending = try readChunk(stream.capacity).map { Data($0) } ?? Data()
                    reachedEnd = pending.isEmpty
                    offset = 0
                }
                let part = try stream.process(pending, from: offset, limit: count - output.count, final: reachedEnd)
                offset += part.consumed
                output.append(part.output)
                if !stream.ended && part.consumed == 0 && part.output.isEmpty {
                    throw FilterError.invalidData
                }
            }
        } catch {
            failed = true
            throw error
        }
        return output.isEmpty ? nil : output
    }
}
