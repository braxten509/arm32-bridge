// Gives Swift collections access to the variable-length descriptions in an audio channel layout.
//
// Used by ManagedAudioChannelLayout and callers that own a C layout.
// Uses the field offsets and alignment of CoreAudio's C types.
//
// Main parts, in order: layout size and allocation, read-only views, mutable views, and comparison.

@_exported import CoreAudio

extension AudioChannelLayout {
    static var descriptionsOffset: Int {
        MemoryLayout<Self>.offset(of: \Self.mChannelDescriptions)!
    }

    public static func sizeInBytes(maximumDescriptions: Int) -> Int {
        precondition(maximumDescriptions >= 0)
        return descriptionsOffset + maximumDescriptions * MemoryLayout<AudioChannelDescription>.stride
    }

    public static func allocate(maximumDescriptions: Int) -> UnsafeMutablePointer {
        let size = sizeInBytes(maximumDescriptions: maximumDescriptions)
        let count = UInt32(maximumDescriptions)
        let bytes = Swift.UnsafeMutableRawPointer.allocate(
            byteCount: max(size, MemoryLayout<Self>.stride),
            alignment: MemoryLayout<Self>.alignment
        )
        let layout = bytes.bindMemory(to: Self.self, capacity: 1)
        layout.initialize(to: Self())
        layout.pointee.mNumberChannelDescriptions = count
        let descriptions = bytes.advanced(by: descriptionsOffset).assumingMemoryBound(to: AudioChannelDescription.self)
        for index in 0..<maximumDescriptions {
            descriptions.advanced(by: index).initialize(to: AudioChannelDescription())
        }
        return UnsafeMutablePointer(layout)
    }

    public struct UnsafePointer: RandomAccessCollection {
        public typealias Element = AudioChannelDescription
        public typealias Index = Int
        public typealias Indices = Range<Int>

        public let unsafePointer: Swift.UnsafePointer<AudioChannelLayout>

        public init(_ pointer: Swift.UnsafePointer<AudioChannelLayout>) {
            unsafePointer = pointer
        }

        public init?(_ pointer: Swift.UnsafePointer<AudioChannelLayout>?) {
            guard let pointer else { return nil }
            self.init(pointer)
        }

        public var count: Int { Int(unsafePointer.pointee.mNumberChannelDescriptions) }
        public var startIndex: Int { 0 }
        public var endIndex: Int { count }

        public subscript(index: Int) -> AudioChannelDescription {
            _read {
                precondition(indices.contains(index))
                let bytes = Swift.UnsafeRawPointer(unsafePointer).advanced(by: AudioChannelLayout.descriptionsOffset)
                yield bytes.assumingMemoryBound(to: AudioChannelDescription.self)[index]
            }
        }
    }

    public struct UnsafeMutablePointer: MutableCollection, RandomAccessCollection {
        public typealias Element = AudioChannelDescription
        public typealias Index = Int
        public typealias Indices = Range<Int>

        public var unsafeMutablePointer: Swift.UnsafeMutablePointer<AudioChannelLayout>
        public var unsafePointer: Swift.UnsafePointer<AudioChannelLayout> {
            Swift.UnsafePointer(unsafeMutablePointer)
        }

        public init(_ pointer: Swift.UnsafeMutablePointer<AudioChannelLayout>) {
            unsafeMutablePointer = pointer
        }

        public init?(_ pointer: Swift.UnsafeMutablePointer<AudioChannelLayout>?) {
            guard let pointer else { return nil }
            self.init(pointer)
        }

        public var count: Int {
            get { Int(unsafeMutablePointer.pointee.mNumberChannelDescriptions) }
            nonmutating set { unsafeMutablePointer.pointee.mNumberChannelDescriptions = UInt32(newValue) }
        }

        public var startIndex: Int { 0 }
        public var endIndex: Int { count }

        public subscript(index: Int) -> AudioChannelDescription {
            _read {
                yield descriptions[index]
            }
            nonmutating _modify {
                yield &descriptions[index]
            }
        }

        private var descriptions: UnsafeMutableBufferPointer<AudioChannelDescription> {
            let bytes = Swift.UnsafeMutableRawPointer(unsafeMutablePointer)
                .advanced(by: AudioChannelLayout.descriptionsOffset)
            return UnsafeMutableBufferPointer(
                start: bytes.assumingMemoryBound(to: AudioChannelDescription.self), count: count
            )
        }
    }
}

extension AudioChannelDescription {
    public static func == (left: AudioChannelDescription, right: AudioChannelDescription) -> Bool {
        left.mChannelLabel == right.mChannelLabel &&
            left.mChannelFlags == right.mChannelFlags &&
            left.mCoordinates.0 == right.mCoordinates.0 &&
            left.mCoordinates.1 == right.mCoordinates.1 &&
            left.mCoordinates.2 == right.mCoordinates.2
    }
}
