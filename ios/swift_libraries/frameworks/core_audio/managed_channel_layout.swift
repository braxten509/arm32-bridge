// Owns an audio channel layout and copies it when a shared value changes.
//
// Used by callers that need a layout to stay alive across calls.
// Uses the pointer views and C layout tags from CoreAudio.
//
// Main parts, in order: ownership, layout properties, pointer access, and the descriptions collection.

import CoreAudio

fileprivate final class ChannelLayoutStorage {
    let pointer: AudioChannelLayout.UnsafePointer
    private let release: (AudioChannelLayout.UnsafePointer) -> Void

    init(
        pointer: AudioChannelLayout.UnsafePointer,
        release: @escaping (AudioChannelLayout.UnsafePointer) -> Void
    ) {
        self.pointer = pointer
        self.release = release
    }

    var mutable: AudioChannelLayout.UnsafeMutablePointer {
        AudioChannelLayout.UnsafeMutablePointer(UnsafeMutablePointer(mutating: pointer.unsafePointer))
    }

    static func allocate(_ count: Int) -> ChannelLayoutStorage {
        let layout = AudioChannelLayout.allocate(maximumDescriptions: count)
        return ChannelLayoutStorage(pointer: .init(layout.unsafePointer)) { layout in
            UnsafeMutableRawPointer(mutating: layout.unsafePointer).deallocate()
        }
    }

    func copy() -> ChannelLayoutStorage {
        let copy = Self.allocate(pointer.count)
        UnsafeMutableRawPointer(copy.mutable.unsafeMutablePointer).copyMemory(
            from: UnsafeRawPointer(pointer.unsafePointer),
            byteCount: AudioChannelLayout.sizeInBytes(maximumDescriptions: pointer.count)
        )
        return copy
    }

    deinit { release(pointer) }
}

public struct ManagedAudioChannelLayout: Equatable {
    private var descriptions: ChannelDescriptions

    public init(
        audioChannelLayoutPointer: AudioChannelLayout.UnsafePointer,
        deallocator: @escaping (AudioChannelLayout.UnsafePointer) -> Void
    ) {
        descriptions = ChannelDescriptions(
            storage: ChannelLayoutStorage(pointer: audioChannelLayoutPointer, release: deallocator)
        )
    }

    public init(tag: AudioChannelLayoutTag) {
        self.init(maximumDescriptions: 0)
        self.tag = tag
    }

    public init(maximumDescriptions: Int) {
        descriptions = ChannelDescriptions(storage: .allocate(maximumDescriptions))
        tag = kAudioChannelLayoutTag_UseChannelDescriptions
    }

    public init(channelDescriptions: [AudioChannelDescription]) {
        self.init(maximumDescriptions: channelDescriptions.count)
        for (index, description) in channelDescriptions.enumerated() {
            descriptions[index] = description
        }
    }

    public var tag: AudioChannelLayoutTag {
        get { descriptions.storage.pointer.unsafePointer.pointee.mChannelLayoutTag }
        set { descriptions.prepareToWrite().unsafeMutablePointer.pointee.mChannelLayoutTag = newValue }
    }

    public var bitmap: AudioChannelBitmap {
        get { descriptions.storage.pointer.unsafePointer.pointee.mChannelBitmap }
        set { descriptions.prepareToWrite().unsafeMutablePointer.pointee.mChannelBitmap = newValue }
    }

    public mutating func setAllToUnknown() {
        let layout = descriptions.prepareToWrite()
        for index in layout.indices {
            layout[index] = AudioChannelDescription()
            layout[index].mChannelLabel = kAudioChannelLabel_Unknown
        }
    }

    public var channelDescriptions: ChannelDescriptions {
        _read { yield descriptions }
        _modify { yield &descriptions }
    }

    public var sizeInBytes: Int {
        AudioChannelLayout.sizeInBytes(maximumDescriptions: descriptions.count)
    }

    public var numberOfChannels: Int {
        switch tag {
        case kAudioChannelLayoutTag_UseChannelDescriptions: return descriptions.count
        case kAudioChannelLayoutTag_UseChannelBitmap: return bitmap.rawValue.nonzeroBitCount
        default: return Int(tag & 0xffff)
        }
    }

    public func withUnsafePointer<Result>(
        _ body: (UnsafePointer<AudioChannelLayout>) throws -> Result
    ) rethrows -> Result {
        try withExtendedLifetime(descriptions.storage) {
            try body(descriptions.storage.pointer.unsafePointer)
        }
    }

    public mutating func withUnsafeMutablePointer<Result>(
        _ body: (UnsafeMutablePointer<AudioChannelLayout>) throws -> Result
    ) rethrows -> Result {
        let layout = descriptions.prepareToWrite()
        defer { withExtendedLifetime(descriptions.storage) {} }
        return try body(layout.unsafeMutablePointer)
    }

    public static func == (left: Self, right: Self) -> Bool {
        left.tag == right.tag && left.bitmap == right.bitmap && left.descriptions == right.descriptions
    }

    public struct ChannelDescriptions: MutableCollection, RandomAccessCollection, Equatable {
        public typealias Element = AudioChannelDescription
        public typealias Index = Int
        public typealias Indices = Range<Int>

        fileprivate var storage: ChannelLayoutStorage

        public var startIndex: Int { 0 }
        public var endIndex: Int { count }
        public var count: Int { storage.pointer.count }

        fileprivate mutating func prepareToWrite() -> AudioChannelLayout.UnsafeMutablePointer {
            if !isKnownUniquelyReferenced(&storage) { storage = storage.copy() }
            return storage.mutable
        }

        public subscript(index: Int) -> AudioChannelDescription {
            _read {
                yield storage.pointer[index]
            }
            _modify {
                let layout = prepareToWrite()
                yield &layout[index]
            }
        }

        public static func == (left: Self, right: Self) -> Bool {
            left.elementsEqual(right, by: { $0 == $1 })
        }
    }
}
