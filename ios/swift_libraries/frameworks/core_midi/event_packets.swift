// Reads and builds word data in a CoreMIDI packet.
//
// Used by games that read or fill MIDI messages.
// Uses the offsets and element types of CoreMIDI's C packets.
//
// Main parts, in order: packet offsets, mutable views, sequences, collections, and owned builders.

@_exported import CoreMIDI

extension MIDIEventPacket {
    static var wordOffset: Int { MemoryLayout<Self>.offset(of: \Self.words)! }
}

public struct UnsafeMutableMIDIEventPacketPointer {
    private let pointer: UnsafeMutablePointer<MIDIEventPacket>

    public init(_ pointer: UnsafeMutablePointer<MIDIEventPacket>) {
        self.pointer = pointer
    }

    public init?(_ pointer: UnsafeMutablePointer<MIDIEventPacket>?) {
        guard let pointer else { return nil }
        self.init(pointer)
    }

    public var count: Int {
        get { Int(pointer.pointee.wordCount) }
        nonmutating set { pointer.pointee.wordCount = UInt32(newValue) }
    }

    public var timeStamp: Int {
        get { Int(bitPattern: UInt(pointer.pointee.timeStamp)) }
        nonmutating set { pointer.pointee.timeStamp = MIDITimeStamp(UInt(bitPattern: newValue)) }
    }
}

extension UnsafeMutableMIDIEventPacketPointer: MutableCollection, RandomAccessCollection {
    public typealias Element = UInt32
    public typealias Index = Int
    public typealias Indices = Range<Int>
    public typealias Iterator = MIDIEventPacket.WordSequence.Iterator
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
        UnsafeMutableRawPointer(pointer).advanced(by: MIDIEventPacket.wordOffset)
            .assumingMemoryBound(to: Element.self)
    }

    public func makeIterator() -> Iterator { UnsafePointer(pointer).sequence().makeIterator() }
}

extension MIDIEventPacket {
    public struct WordSequence: Sequence {
        public typealias Element = UInt32

        fileprivate let collection: WordCollection

        public var count: Int { collection.count }
        public func makeIterator() -> Iterator { Iterator(self) }

        public struct Iterator: IteratorProtocol {
            public typealias Element = UInt32

            private var cursor: IndexingIterator<WordCollection>

            public init(_ sequence: WordSequence) {
                cursor = sequence.collection.makeIterator()
            }

            public mutating func next() -> Element? { cursor.next() }
        }
    }

    public struct WordCollection: RandomAccessCollection {
        public typealias Element = UInt32
        public typealias Index = Int
        public typealias Indices = Range<Int>

        private let pointer: UnsafePointer<MIDIEventPacket>

        public init(_ pointer: UnsafePointer<MIDIEventPacket>) {
            self.pointer = pointer
        }

        public init?(_ pointer: UnsafePointer<MIDIEventPacket>?) {
            guard let pointer else { return nil }
            self.init(pointer)
        }

        public var count: Int { Int(pointer.pointee.wordCount) }
        public var startIndex: Int { 0 }
        public var endIndex: Int { count }

        public subscript(index: Int) -> Element {
            precondition(indices.contains(index))
            let bytes = UnsafeRawPointer(pointer).advanced(by: MIDIEventPacket.wordOffset)
            return bytes.assumingMemoryBound(to: Element.self)[index]
        }
    }
}

extension UnsafePointer where Pointee == MIDIEventPacket {
    public func sequence() -> MIDIEventPacket.WordSequence { .init(collection: words()) }
    public func words() -> MIDIEventPacket.WordCollection { .init(self) }
}

extension MIDIEventPacket {
    public class Builder {
        private let packet: UnsafeMutablePointer<MIDIEventPacket>
        private let storage: UnsafeMutableRawPointer
        public var capacity: Int { maximumCount }
        private let maximumCount: Int

        public init(maximumNumberMIDIWords: Int) {
            precondition(maximumNumberMIDIWords >= 0 && maximumNumberMIDIWords <= 64)
            maximumCount = maximumNumberMIDIWords
            let bytes = MIDIEventPacket.wordOffset + maximumCount * MemoryLayout<UInt32>.stride
            storage = UnsafeMutableRawPointer.allocate(
                byteCount: max(bytes, MemoryLayout<MIDIEventPacket>.stride),
                alignment: MemoryLayout<MIDIEventPacket>.alignment
            )
            packet = storage.bindMemory(to: MIDIEventPacket.self, capacity: 1)
            packet.initialize(to: MIDIEventPacket())
        }

        deinit { storage.deallocate() }

        public var count: Int { Int(packet.pointee.wordCount) }
        public var timeStamp: Int {
            get { UnsafeMutableMIDIEventPacketPointer(packet).timeStamp }
            set { UnsafeMutableMIDIEventPacketPointer(packet).timeStamp = newValue }
        }

        public func append(_ midiWords: UInt32...) {
            let previousCount = count
            precondition(midiWords.count <= capacity - previousCount)
            let view = UnsafeMutableMIDIEventPacketPointer(packet)
            view.count += midiWords.count
            for (index, value) in midiWords.enumerated() { view[previousCount + index] = value }
        }

        public func withUnsafePointer<Result>(_ body: (UnsafePointer<MIDIEventPacket>) -> Result) -> Result {
            withExtendedLifetime(self) { body(UnsafePointer(packet)) }
        }

        public func withUnsafeMutableMIDIEventPacketPointer<Result>(
            _ body: (inout UnsafeMutableMIDIEventPacketPointer) -> Result
        ) -> Result {
            var view = UnsafeMutableMIDIEventPacketPointer(packet)
            return withExtendedLifetime(self) { body(&view) }
        }
    }
}
