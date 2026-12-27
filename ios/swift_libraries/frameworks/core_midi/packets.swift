// Reads and builds byte data in a CoreMIDI packet.
//
// Used by games that read or fill MIDI messages.
// Uses the offsets and element types of CoreMIDI's C packets.
//
// Main parts, in order: packet offsets, mutable views, sequences, collections, and owned builders.

@_exported import CoreMIDI

extension MIDIPacket {
    static var byteOffset: Int { MemoryLayout<Self>.offset(of: \Self.data)! }
}

public struct UnsafeMutableMIDIPacketPointer {
    private let pointer: UnsafeMutablePointer<MIDIPacket>

    public init(_ pointer: UnsafeMutablePointer<MIDIPacket>) {
        self.pointer = pointer
    }

    public init?(_ pointer: UnsafeMutablePointer<MIDIPacket>?) {
        guard let pointer else { return nil }
        self.init(pointer)
    }

    public var count: Int {
        get { Int(pointer.pointee.length) }
        nonmutating set { pointer.pointee.length = UInt16(newValue) }
    }

    public var timeStamp: Int {
        get { Int(bitPattern: UInt(pointer.pointee.timeStamp)) }
        nonmutating set { pointer.pointee.timeStamp = MIDITimeStamp(UInt(bitPattern: newValue)) }
    }
}

extension UnsafeMutableMIDIPacketPointer: MutableCollection, RandomAccessCollection {
    public typealias Element = UInt8
    public typealias Index = Int
    public typealias Indices = Range<Int>
    public typealias Iterator = MIDIPacket.ByteSequence.Iterator
    public typealias SubSequence = Slice<Self>

    public var startIndex: Int { 0 }
    public var endIndex: Int { count }

    public subscript(index: Int) -> Element {
        get {
            precondition(indices.contains(index))
            return elements[index]
        }
        nonmutating set {
            precondition(indices.contains(index))
            elements[index] = newValue
        }
    }

    private var elements: UnsafeMutablePointer<Element> {
        UnsafeMutableRawPointer(pointer).advanced(by: MIDIPacket.byteOffset)
            .assumingMemoryBound(to: Element.self)
    }

    public func makeIterator() -> Iterator { UnsafePointer(pointer).sequence().makeIterator() }
}

extension MIDIPacket {
    public struct ByteSequence: Sequence {
        public typealias Element = UInt8

        fileprivate let collection: ByteCollection

        public var count: Int { collection.count }
        public func makeIterator() -> Iterator { Iterator(self) }

        public struct Iterator: IteratorProtocol {
            public typealias Element = UInt8

            private var cursor: IndexingIterator<ByteCollection>

            public init(_ sequence: ByteSequence) {
                cursor = sequence.collection.makeIterator()
            }

            public mutating func next() -> Element? { cursor.next() }
        }
    }

    public struct ByteCollection: RandomAccessCollection {
        public typealias Element = UInt8
        public typealias Index = Int
        public typealias Indices = Range<Int>

        private let pointer: UnsafePointer<MIDIPacket>

        public init(_ pointer: UnsafePointer<MIDIPacket>) {
            self.pointer = pointer
        }

        public init?(_ pointer: UnsafePointer<MIDIPacket>?) {
            guard let pointer else { return nil }
            self.init(pointer)
        }

        public var count: Int { Int(pointer.pointee.length) }
        public var startIndex: Int { 0 }
        public var endIndex: Int { count }

        public subscript(index: Int) -> Element {
            precondition(indices.contains(index))
            let bytes = UnsafeRawPointer(pointer).advanced(by: MIDIPacket.byteOffset)
            return bytes.assumingMemoryBound(to: Element.self)[index]
        }
    }
}

extension UnsafePointer where Pointee == MIDIPacket {
    public func sequence() -> MIDIPacket.ByteSequence { .init(collection: bytes()) }
    public func bytes() -> MIDIPacket.ByteCollection { .init(self) }
}

extension MIDIPacket {
    public class Builder {
        private let packet: UnsafeMutablePointer<MIDIPacket>
        private let storage: UnsafeMutableRawPointer
        public var capacity: Int { maximumCount }
        private let maximumCount: Int

        public init(maximumNumberMIDIBytes: Int) {
            precondition(maximumNumberMIDIBytes >= 0 && maximumNumberMIDIBytes <= Int(UInt16.max))
            maximumCount = maximumNumberMIDIBytes
            let bytes = MIDIPacket.byteOffset + maximumCount * MemoryLayout<UInt8>.stride
            storage = UnsafeMutableRawPointer.allocate(
                byteCount: max(bytes, MemoryLayout<MIDIPacket>.stride),
                alignment: MemoryLayout<MIDIPacket>.alignment
            )
            packet = storage.bindMemory(to: MIDIPacket.self, capacity: 1)
            packet.initialize(to: MIDIPacket())
        }

        deinit { storage.deallocate() }

        public var count: Int { Int(packet.pointee.length) }
        public var timeStamp: Int {
            get { UnsafeMutableMIDIPacketPointer(packet).timeStamp }
            set { UnsafeMutableMIDIPacketPointer(packet).timeStamp = newValue }
        }

        public func append(_ midiBytes: UInt8...) {
            let previousCount = count
            precondition(midiBytes.count <= capacity - previousCount)
            let view = UnsafeMutableMIDIPacketPointer(packet)
            view.count += midiBytes.count
            for (index, value) in midiBytes.enumerated() { view[previousCount + index] = value }
        }

        public func withUnsafePointer<Result>(_ body: (UnsafePointer<MIDIPacket>) -> Result) -> Result {
            withExtendedLifetime(self) { body(UnsafePointer(packet)) }
        }

        public func withUnsafeMutableMIDIPacketPointer<Result>(
            _ body: (inout UnsafeMutableMIDIPacketPointer) -> Result
        ) -> Result {
            var view = UnsafeMutableMIDIPacketPointer(packet)
            return withExtendedLifetime(self) { body(&view) }
        }
    }
}
