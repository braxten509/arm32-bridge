// Walks and builds lists of MIDI words without copying the packets.
//
// Used by games that send or receive MIDI messages.
// Uses the packed lists and append calls of CoreMIDI.
//
// Main parts, in order: packet positions, list sequences, mutable views, and owned builders.

@_exported import CoreMIDI

extension MIDIEventList {
    static var firstPacketOffset: Int { MemoryLayout<Self>.offset(of: \Self.packet)! }

    static func firstPacket(_ list: UnsafePointer<Self>) -> UnsafePointer<MIDIEventPacket> {
        UnsafeRawPointer(list).advanced(by: firstPacketOffset).assumingMemoryBound(to: MIDIEventPacket.self)
    }

    static func nextPacket(_ packet: UnsafePointer<MIDIEventPacket>) -> UnsafePointer<MIDIEventPacket> {
        let count = Int(packet.pointee.wordCount)
        let bytes = MIDIEventPacket.wordOffset + count * MemoryLayout<UInt32>.stride
        let aligned = (bytes + 3) & ~3
        return UnsafeRawPointer(packet).advanced(by: aligned).assumingMemoryBound(to: MIDIEventPacket.self)
    }

    public static func sizeInBytes(pktList: UnsafePointer<Self>) -> Int {
        let bytes = UnsafeRawPointer(pktList)
        let last: UnsafePointer<MIDIEventPacket>? = pktList.unsafeSequence().reduce(nil) { _, packet in packet }
        guard let last else {
            return firstPacketOffset
        }
        return bytes.distance(to: UnsafeRawPointer(nextPacket(last)))
    }

    public struct UnsafeSequence: Sequence {
        public typealias Element = UnsafePointer<MIDIEventPacket>

        fileprivate let pointer: UnsafePointer<MIDIEventList>

        public var count: Int { Int(pointer.pointee.numPackets) }
        public func makeIterator() -> Iterator { Iterator(self) }

        public struct Iterator: IteratorProtocol {
            public typealias Element = UnsafePointer<MIDIEventPacket>

            private var remaining: Int
            private var cursor: Element

            public init(_ sequence: UnsafeSequence) {
                remaining = sequence.count
                cursor = MIDIEventList.firstPacket(sequence.pointer)
            }

            public mutating func next() -> Element? {
                guard remaining > 0 else { return nil }
                let packet = cursor
                remaining -= 1
                if remaining > 0 { cursor = MIDIEventList.nextPacket(packet) }
                return packet
            }
        }
    }
}

extension UnsafePointer where Pointee == MIDIEventList {
    public func unsafeSequence() -> MIDIEventList.UnsafeSequence { .init(pointer: self) }
}

public struct UnsafeMutableMIDIEventListPointer: Sequence {
    public typealias Element = UnsafePointer<MIDIEventPacket>
    public typealias Iterator = MIDIEventList.UnsafeSequence.Iterator

    private let pointer: UnsafeMutablePointer<MIDIEventList>
    private let capacity: Int

    public var listSizeInBytes: Int { capacity }
    public var lastPacket: UnsafeMutablePointer<MIDIEventPacket>? {
        let last: Element? = reduce(nil) { _, packet in packet }
        return last.map { UnsafeMutablePointer(mutating: $0) }
    }

    public var midiProtocol: MIDIProtocolID { pointer.pointee.`protocol` }
    public var count: Int { Int(pointer.pointee.numPackets) }

    public init(_ pointer: UnsafeMutablePointer<MIDIEventList>, wordSize: Int, inProtocol: MIDIProtocolID) {
        precondition(wordSize >= 0)
        self.pointer = pointer
        capacity = wordSize * MemoryLayout<UInt32>.stride
        precondition(capacity >= MIDIEventList.firstPacketOffset)
        MIDIEventListInit(pointer, inProtocol)
    }

    public init?(_ pointer: UnsafeMutablePointer<MIDIEventList>?, wordSize: Int) {
        guard let pointer else { return nil }
        precondition(wordSize >= 0)
        self.pointer = pointer
        capacity = wordSize * MemoryLayout<UInt32>.stride
        precondition(capacity >= MIDIEventList.firstPacketOffset)
    }

    public mutating func clear() {
        _ = MIDIEventListInit(pointer, midiProtocol)
    }

    @discardableResult
    public mutating func append(timestamp: MIDITimeStamp, words: [UInt32]) -> Element? {
        let current = lastPacket ?? UnsafeMutablePointer(mutating: MIDIEventList.firstPacket(UnsafePointer(pointer)))
        let appended: UnsafeMutablePointer<MIDIEventPacket>? = words.withUnsafeBufferPointer { buffer in
            var empty: UInt32 = 0
            return withUnsafePointer(to: &empty) { emptyPointer in
                MIDIEventListAdd(
                    pointer, numericCast(capacity), current, timestamp,
                    numericCast(buffer.count), buffer.baseAddress ?? emptyPointer
                )
            }
        }
        return appended.map { UnsafePointer($0) }
    }

    public func makeIterator() -> Iterator { UnsafePointer(pointer).unsafeSequence().makeIterator() }
}

extension MIDIEventList {
    public class Builder {
        private let list: UnsafeMutablePointer<MIDIEventList>
        private let storage: UnsafeMutableRawPointer
        private var view: UnsafeMutableMIDIEventListPointer

        public init(inProtocol: MIDIProtocolID, wordSize: Int) {
            precondition(wordSize >= 0)
            let bytes = wordSize * MemoryLayout<UInt32>.stride
            storage = UnsafeMutableRawPointer.allocate(
                byteCount: max(bytes, MemoryLayout<MIDIEventList>.stride),
                alignment: MemoryLayout<MIDIEventList>.alignment
            )
            list = storage.bindMemory(to: MIDIEventList.self, capacity: 1)
            list.initialize(to: MIDIEventList())
            view = UnsafeMutableMIDIEventListPointer(list, wordSize: wordSize, inProtocol: inProtocol)
            view.clear()
        }

        deinit { storage.deallocate() }

        @discardableResult
        public func append(timestamp: MIDITimeStamp, words: [UInt32]) -> UnsafePointer<MIDIEventPacket>? {
            view.append(timestamp: timestamp, words: words)
        }

        public func clear() { view.clear() }
        public var count: Int { view.count }

        public func withUnsafePointer<Result>(_ body: (UnsafePointer<MIDIEventList>) -> Result) -> Result {
            withExtendedLifetime(self) { body(UnsafePointer(list)) }
        }

        public func withUnsafeMutableMIDIEventListPointer<Result>(
            _ body: (inout UnsafeMutableMIDIEventListPointer) -> Result
        ) -> Result {
            withExtendedLifetime(self) { body(&view) }
        }
    }
}
