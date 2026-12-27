// Walks and builds lists of MIDI bytes without copying the packets.
//
// Used by games that send or receive MIDI messages.
// Uses the packed lists and append calls of CoreMIDI.
//
// Main parts, in order: packet positions, list sequences, mutable views, and owned builders.

@_exported import CoreMIDI

extension MIDIPacketList {
    static var firstPacketOffset: Int { MemoryLayout<Self>.offset(of: \Self.packet)! }

    static func firstPacket(_ list: UnsafePointer<Self>) -> UnsafePointer<MIDIPacket> {
        UnsafeRawPointer(list).advanced(by: firstPacketOffset).assumingMemoryBound(to: MIDIPacket.self)
    }

    static func nextPacket(_ packet: UnsafePointer<MIDIPacket>) -> UnsafePointer<MIDIPacket> {
        let count = Int(packet.pointee.length)
        let bytes = MIDIPacket.byteOffset + count * MemoryLayout<UInt8>.stride
        let aligned = (bytes + 3) & ~3
        return UnsafeRawPointer(packet).advanced(by: aligned).assumingMemoryBound(to: MIDIPacket.self)
    }

    public static func sizeInBytes(pktList: UnsafePointer<Self>) -> Int {
        let bytes = UnsafeRawPointer(pktList)
        let last: UnsafePointer<MIDIPacket>? = pktList.unsafeSequence().reduce(nil) { _, packet in packet }
        guard let last else {
            return firstPacketOffset
        }
        return bytes.distance(to: UnsafeRawPointer(nextPacket(last)))
    }

    public struct UnsafeSequence: Sequence {
        public typealias Element = UnsafePointer<MIDIPacket>

        fileprivate let pointer: UnsafePointer<MIDIPacketList>

        public var count: Int { Int(pointer.pointee.numPackets) }
        public func makeIterator() -> Iterator { Iterator(self) }

        public struct Iterator: IteratorProtocol {
            public typealias Element = UnsafePointer<MIDIPacket>

            private var remaining: Int
            private var cursor: Element

            public init(_ sequence: UnsafeSequence) {
                remaining = sequence.count
                cursor = MIDIPacketList.firstPacket(sequence.pointer)
            }

            public mutating func next() -> Element? {
                guard remaining > 0 else { return nil }
                let packet = cursor
                remaining -= 1
                if remaining > 0 { cursor = MIDIPacketList.nextPacket(packet) }
                return packet
            }
        }
    }
}

extension UnsafePointer where Pointee == MIDIPacketList {
    public func unsafeSequence() -> MIDIPacketList.UnsafeSequence { .init(pointer: self) }
}

public struct UnsafeMutableMIDIPacketListPointer: Sequence {
    public typealias Element = UnsafePointer<MIDIPacket>
    public typealias Iterator = MIDIPacketList.UnsafeSequence.Iterator

    private let pointer: UnsafeMutablePointer<MIDIPacketList>
    private let capacity: Int

    public var listSizeInBytes: Int { capacity }
    public var lastPacket: UnsafeMutablePointer<MIDIPacket>? {
        let last: Element? = reduce(nil) { _, packet in packet }
        return last.map { UnsafeMutablePointer(mutating: $0) }
    }

    public var count: Int { Int(pointer.pointee.numPackets) }

    public init(_ pointer: UnsafeMutablePointer<MIDIPacketList>, byteSize: Int) {
        precondition(byteSize >= 0)
        self.pointer = pointer
        capacity = byteSize * MemoryLayout<UInt8>.stride
        precondition(capacity >= MIDIPacketList.firstPacketOffset)
    }

    public init?(_ pointer: UnsafeMutablePointer<MIDIPacketList>?, byteSize: Int) {
        guard let pointer else { return nil }
        precondition(byteSize >= 0)
        self.pointer = pointer
        capacity = byteSize * MemoryLayout<UInt8>.stride
        precondition(capacity >= MIDIPacketList.firstPacketOffset)
    }

    public mutating func clear() {
        _ = MIDIPacketListInit(pointer)
    }

    @discardableResult
    public mutating func append(timestamp: MIDITimeStamp, data: [UInt8]) -> Element? {
        let current = lastPacket ?? UnsafeMutablePointer(mutating: MIDIPacketList.firstPacket(UnsafePointer(pointer)))
        let appended: UnsafeMutablePointer<MIDIPacket>? = data.withUnsafeBufferPointer { buffer in
            var empty: UInt8 = 0
            return withUnsafePointer(to: &empty) { emptyPointer in
                MIDIPacketListAdd(
                    pointer, numericCast(capacity), current, timestamp,
                    numericCast(buffer.count), buffer.baseAddress ?? emptyPointer
                )
            }
        }
        return appended.map { UnsafePointer($0) }
    }

    public func makeIterator() -> Iterator { UnsafePointer(pointer).unsafeSequence().makeIterator() }
}

extension MIDIPacketList {
    public class Builder {
        private let list: UnsafeMutablePointer<MIDIPacketList>
        private let storage: UnsafeMutableRawPointer
        private var view: UnsafeMutableMIDIPacketListPointer

        public init(byteSize: Int) {
            precondition(byteSize >= 0)
            let bytes = byteSize * MemoryLayout<UInt8>.stride
            storage = UnsafeMutableRawPointer.allocate(
                byteCount: max(bytes, MemoryLayout<MIDIPacketList>.stride),
                alignment: MemoryLayout<MIDIPacketList>.alignment
            )
            list = storage.bindMemory(to: MIDIPacketList.self, capacity: 1)
            list.initialize(to: MIDIPacketList())
            view = UnsafeMutableMIDIPacketListPointer(list, byteSize: byteSize)
            view.clear()
        }

        deinit { storage.deallocate() }

        @discardableResult
        public func append(timestamp: MIDITimeStamp, data: [UInt8]) -> UnsafePointer<MIDIPacket>? {
            view.append(timestamp: timestamp, data: data)
        }

        public func clear() { view.clear() }
        public var count: Int { view.count }

        public func withUnsafePointer<Result>(_ body: (UnsafePointer<MIDIPacketList>) -> Result) -> Result {
            withExtendedLifetime(self) { body(UnsafePointer(list)) }
        }

        public func withUnsafeMutableMIDIPacketListPointer<Result>(
            _ body: (inout UnsafeMutableMIDIPacketListPointer) -> Result
        ) -> Result {
            withExtendedLifetime(self) { body(&view) }
        }
    }
}
