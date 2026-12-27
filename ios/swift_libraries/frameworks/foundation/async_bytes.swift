// Bytes that arrive over time, one by one, from files and web addresses, and their letters and lines.
//
// Used by: `URL.resourceBytes`, `URL.lines`, `FileHandle.bytes`, `URLSession.bytes`, programs.
// Uses: `FileHandle`, `URLSession` (through `new_url_session.swift`).
//
// Main parts, in order: `_AsyncBytesBuffer`, the bytes of a file and of an address, and the sequences of scalars,
// letters and lines.
// The stored fields and the short inlined calls are fixed: programs carry their own copies of them.

/// Holds the bytes read ahead, and reads more when they run out.
@usableFromInline
@frozen internal struct _AsyncBytesBuffer : @unchecked Sendable {
    /// The memory and the way to fill it.
    final class Storage {
        let memory: UnsafeMutableRawPointer
        let capacity: Int
        var isFinished = false
        /// Fills the memory and tells how many bytes it wrote; none means the end.
        var fill: (UnsafeMutableRawBufferPointer) async throws -> Int

        init(capacity: Int, fill: @escaping (UnsafeMutableRawBufferPointer) async throws -> Int) {
            memory = .allocate(byteCount: max(capacity, 1), alignment: 1)
            self.capacity = capacity
            self.fill = fill
        }

        deinit { memory.deallocate() }
    }

    internal var storage: AnyObject? = nil
    @usableFromInline
    internal var nextPointer: UnsafeMutableRawPointer
    @usableFromInline
    internal var endPointer: UnsafeMutableRawPointer

    @usableFromInline
    internal init(capacity: Int) {
        self.init(capacity: capacity) { _ in 0 }
    }

    internal init(capacity: Int, fill: @escaping (UnsafeMutableRawBufferPointer) async throws -> Int) {
        let made = Storage(capacity: capacity, fill: fill)
        storage = made
        nextPointer = made.memory
        endPointer = made.memory
    }

    @usableFromInline
    @inline(never) internal mutating func reloadBufferAndNext() async throws -> UInt8? {
        guard let held = storage as? Storage, !held.isFinished else { return nil }
        try Task.checkCancellation()
        do {
            let count = try await held.fill(UnsafeMutableRawBufferPointer(start: held.memory, count: held.capacity))
            nextPointer = held.memory
            endPointer = held.memory + count
        } catch {
            held.isFinished = true
            throw error
        }
        guard nextPointer != endPointer else {
            held.isFinished = true
            return nil
        }
        return try await next()
    }

    @inlinable @inline(__always) internal mutating func next() async throws -> UInt8? {
        if _fastPath(nextPointer != endPointer) {
            let byte = nextPointer.load(fromByteOffset: 0, as: UInt8.self)
            nextPointer = nextPointer + 1
            return byte
        }
        return try await reloadBufferAndNext()
    }
}

private let readAhead = 16 * 1024

/// Reads from an open file away from the caller's thread, so a slow file stops nobody.
private enum FileReader {
    private static let queue = DispatchQueue(label: "gamebridge.file-bytes", attributes: .concurrent)

    static func read(_ file: Int32, into memory: UnsafeMutableRawBufferPointer) async throws -> Int {
        nonisolated(unsafe) let memory = memory
        return try await withCheckedThrowingContinuation { (waiting: CheckedContinuation<Int, Error>) in
            queue.async {
                var count: Int
                repeat { count = Darwin.read(file, memory.baseAddress, memory.count) } while count < 0 && errno == EINTR
                if count < 0 {
                    waiting.resume(throwing: NSError(domain: NSPOSIXErrorDomain, code: Int(errno)))
                } else {
                    waiting.resume(returning: count)
                }
            }
        }
    }
}

extension FileHandle {
    /// The bytes of an open file, from its current place to its end.
    public struct AsyncBytes : AsyncSequence, Sendable {
        public typealias Element = UInt8
        public typealias AsyncIterator = FileHandle.AsyncBytes.Iterator
        nonisolated(unsafe) var handle: FileHandle

        public func makeAsyncIterator() -> Iterator { Iterator(handle) }

        @frozen public struct Iterator : AsyncIteratorProtocol, Sendable {
            public typealias Element = UInt8
            @usableFromInline
            internal var buffer: _AsyncBytesBuffer

            init(_ handle: FileHandle) {
                nonisolated(unsafe) let handle = handle
                buffer = _AsyncBytesBuffer(capacity: readAhead) {
                    try await FileReader.read(handle.fileDescriptor, into: $0)
                }
            }

            @inlinable @inline(__always) public mutating func next() async throws -> UInt8? {
                return try await buffer.next()
            }
        }
    }

    public var bytes: AsyncBytes { AsyncBytes(handle: self) }
}

extension URL {
    /// The bytes behind an address: a file's, or a server's answer.
    public struct AsyncBytes : AsyncSequence, Sendable {
        public typealias Element = UInt8
        var url: URL

        /// Opens the address when its first byte is asked for.
        final class Source : @unchecked Sendable {
            var handle: FileHandle?
            var stream: URLSession.AsyncBytes.Iterator?

            func fill(_ url: URL, _ memory: UnsafeMutableRawBufferPointer) async throws -> Int {
                if url.isFileURL {
                    if handle == nil { handle = try FileHandle(forReadingFrom: url) }
                    return try await FileReader.read(handle!.fileDescriptor, into: memory)
                }
                if stream == nil {
                    let (bytes, _) = try await URLSession.shared.bytes(from: url)
                    stream = bytes.makeAsyncIterator()
                }
                return try await stream!.buffer.take(into: memory)
            }
        }

        @frozen public struct AsyncIterator : AsyncIteratorProtocol, Sendable {
            @usableFromInline
            internal var buffer: _AsyncBytesBuffer = _AsyncBytesBuffer(capacity: 0)

            init(_ url: URL) {
                let source = Source()
                buffer = _AsyncBytesBuffer(capacity: readAhead) { try await source.fill(url, $0) }
            }

            @inlinable @inline(__always) public mutating func next() async throws -> UInt8? {
                return try await buffer.next()
            }

            public typealias Element = UInt8
        }

        public func makeAsyncIterator() -> AsyncIterator { AsyncIterator(url) }
    }

    public var resourceBytes: AsyncBytes { AsyncBytes(url: self) }

    /// The lines of the text behind the address.
    public var lines: AsyncLineSequence<AsyncBytes> { resourceBytes.lines }
}

extension _AsyncBytesBuffer {
    /// Moves the bytes that are ready into `memory`, waiting for more when there are none.
    mutating func take(into memory: UnsafeMutableRawBufferPointer) async throws -> Int {
        guard memory.count > 0, let first = try await next() else { return 0 }
        memory[0] = first
        let count = min(endPointer - nextPointer, memory.count - 1)
        if count > 0 {
            memory.baseAddress!.advanced(by: 1).copyMemory(from: nextPointer, byteCount: count)
            nextPointer += count
        }
        return count + 1
    }
}

// MARK: Text

/// The Unicode scalars of bytes in UTF-8. Bytes that make no scalar give U+FFFD.
public struct AsyncUnicodeScalarSequence<Base> : AsyncSequence where Base : AsyncSequence, Base.Element == UInt8 {
    public typealias Element = UnicodeScalar
    var base: Base

    @frozen public struct AsyncIterator : AsyncIteratorProtocol {
        @usableFromInline
        internal var _base: Base.AsyncIterator
        @usableFromInline
        internal var _leftover: UInt8? = nil

        init(_ base: Base.AsyncIterator) { _base = base }

        /// How many more bytes belong to the scalar a byte starts.
        @inlinable @inline(__always) internal func _expectedContinuationCountForByte(_ byte: UInt8) -> Int? {
            switch byte {
            case 0..<0x80: return 0
            case 0xC0..<0xE0: return 1
            case 0xE0..<0xF0: return 2
            case 0xF0..<0xF8: return 3
            default: return nil
            }
        }

        @inlinable internal mutating func _nextComplexScalar(_ first: UInt8) async rethrows -> UnicodeScalar? {
            guard let expected = _expectedContinuationCountForByte(first) else { return "\u{FFFD}" }
            var bytes = [first]
            while bytes.count <= expected, let next = try await _base.next() {
                guard UTF8.isContinuation(next) else {
                    _leftover = next
                    break
                }
                bytes.append(next)
            }
            return String(decoding: bytes, as: UTF8.self).unicodeScalars.first
        }

        @inlinable @inline(__always) public mutating func next() async rethrows -> UnicodeScalar? {
            if let leftover = _leftover {
                _leftover = nil
                return try await _nextComplexScalar(leftover)
            }
            guard let byte = try await _base.next() else { return nil }
            return UTF8.isASCII(byte) ? UnicodeScalar(byte) : try await _nextComplexScalar(byte)
        }

        public typealias Element = UnicodeScalar
    }

    public func makeAsyncIterator() -> AsyncIterator { AsyncIterator(base.makeAsyncIterator()) }
}

/// The letters of bytes in UTF-8.
public struct AsyncCharacterSequence<Base> : AsyncSequence where Base : AsyncSequence, Base.Element == UInt8 {
    public typealias Element = Character
    var base: Base

    @frozen public struct AsyncIterator : AsyncIteratorProtocol {
        @usableFromInline
        internal var remaining: AsyncUnicodeScalarSequence<Base>.AsyncIterator
        @usableFromInline
        internal var accumulator: String = ""

        init(_ remaining: AsyncUnicodeScalarSequence<Base>.AsyncIterator) { self.remaining = remaining }

        @inlinable @inline(__always) public mutating func next() async rethrows -> Character? {
            while let scalar = try await remaining.next() {
                accumulator.unicodeScalars.append(scalar)
                if accumulator.count > 1 { return accumulator.removeFirst() }
            }
            return accumulator.isEmpty ? nil : accumulator.removeFirst()
        }

        public typealias Element = Character
    }

    public func makeAsyncIterator() -> AsyncIterator {
        AsyncIterator(AsyncUnicodeScalarSequence(base: base).makeAsyncIterator())
    }
}

/// The lines of bytes in UTF-8, without their ends. Empty lines are left out.
public struct AsyncLineSequence<Base> : AsyncSequence where Base : AsyncSequence, Base.Element == UInt8 {
    public typealias Element = String
    var base: Base

    public struct AsyncIterator : AsyncIteratorProtocol {
        public typealias Element = String
        var source: Base.AsyncIterator
        var line: [UInt8] = []

        public mutating func next() async rethrows -> String? {
            while let byte = try await source.next() {
                switch byte {
                case 0x0A...0x0D:
                    if let text = taken(leaving: 0) { return text }
                case 0x85 where line.last == 0xC2:
                    if let text = taken(leaving: 1) { return text }
                case 0xA8 where line.suffix(2) == [0xE2, 0x80], 0xA9 where line.suffix(2) == [0xE2, 0x80]:
                    if let text = taken(leaving: 2) { return text }
                default:
                    line.append(byte)
                }
            }
            return taken(leaving: 0)
        }

        /// The line so far, without the bytes that began its end mark.
        private mutating func taken(leaving count: Int) -> String? {
            defer { line.removeAll(keepingCapacity: true) }
            return line.count > count ? String(decoding: line.dropLast(count), as: UTF8.self) : nil
        }
    }

    public func makeAsyncIterator() -> AsyncIterator { AsyncIterator(source: base.makeAsyncIterator()) }
}

extension AsyncUnicodeScalarSequence : Sendable where Base : Sendable {}
extension AsyncUnicodeScalarSequence.AsyncIterator : Sendable where Base.AsyncIterator : Sendable {}
extension AsyncCharacterSequence : Sendable where Base : Sendable {}
extension AsyncCharacterSequence.AsyncIterator : Sendable where Base.AsyncIterator : Sendable {}
extension AsyncLineSequence : Sendable where Base : Sendable {}
extension AsyncLineSequence.AsyncIterator : Sendable where Base.AsyncIterator : Sendable {}

extension AsyncSequence where Self.Element == UInt8 {
    public var lines: AsyncLineSequence<Self> { AsyncLineSequence(base: self) }
    public var characters: AsyncCharacterSequence<Self> { AsyncCharacterSequence(base: self) }
    public var unicodeScalars: AsyncUnicodeScalarSequence<Self> { AsyncUnicodeScalarSequence(base: self) }
}
