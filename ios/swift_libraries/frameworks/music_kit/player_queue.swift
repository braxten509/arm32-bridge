// What a player would play next: entries, and the queue that orders them.
//
// Used by `player.swift` and by programs that fill a queue.
// Uses the items' own titles and artwork.
//
// Main parts, in order: an entry, the queue, and the app player's queue with its entries.

import Combine
import Foundation
import Observation

extension MusicPlayer {
    public class Queue: ObservableObject, ExpressibleByArrayLiteral {
        public typealias ArrayLiteralElement = any PlayableMusicItem

        private let registrar = ObservationRegistrar()
        private let changes = ObservableObjectPublisher()
        var held: [MusicPlayer.Queue.Entry]
        private var index: Int?
        private var isListened = true

        init(entries: [MusicPlayer.Queue.Entry], start: MusicPlayer.Queue.Entry?) {
            held = entries
            index = entries.firstIndex { $0.id == start?.id } ?? (entries.isEmpty ? nil : 0)
        }

        public required init<S, PlayableMusicItemType>(
            for playableItems: S, startingAt startPlayableItem: S.Element? = nil
        ) where S: Sequence, PlayableMusicItemType: PlayableMusicItem, PlayableMusicItemType == S.Element {
            var entries: [MusicPlayer.Queue.Entry] = []
            var start: Int?
            for item in playableItems {
                if item.id == startPlayableItem?.id { start = entries.count }
                entries.append(MusicPlayer.Queue.Entry(item))
            }
            held = entries
            index = start ?? (entries.isEmpty ? nil : 0)
        }

        public required init<S>(
            _ entries: S, startingAt startEntry: S.Element? = nil
        ) where S: Sequence, S.Element == MusicPlayer.Queue.Entry {
            held = Array(entries)
            index = held.firstIndex { $0.id == startEntry?.id } ?? (held.isEmpty ? nil : 0)
        }

        public required init(album: Album, startingAt startTrack: Track) {
            held = (album.tracks.map { Array($0) } ?? [startTrack]).map { MusicPlayer.Queue.Entry($0) }
            index = held.firstIndex { $0.item?.id == startTrack.id } ?? 0
        }

        public required init(playlist: Playlist, startingAt startPlaylistEntry: Playlist.Entry) {
            held = (playlist.entries.map { Array($0) } ?? [startPlaylistEntry]).map { MusicPlayer.Queue.Entry($0) }
            index = held.firstIndex { $0.item?.id == startPlaylistEntry.id } ?? 0
        }

        public required convenience init(arrayLiteral elements: any PlayableMusicItem...) {
            self.init(elements.map { MusicPlayer.Queue.Entry($0) })
        }

        private func changed(_ change: () -> Void) {
            changes.send()
            registrar.withMutation(of: self, keyPath: \.currentEntry) { change() }
        }

        func step(by amount: Int) {
            guard let index, held.indices.contains(index + amount) else { return }
            changed { self.index = index + amount }
        }

        public var currentEntry: MusicPlayer.Queue.Entry? {
            get {
                registrar.access(self, keyPath: \.currentEntry)
                guard let index, held.indices.contains(index) else { return nil }
                return held[index]
            }
            set {
                changed {
                    guard let newValue else {
                        index = nil
                        return
                    }
                    if let found = held.firstIndex(of: newValue) {
                        index = found
                    } else {
                        held.append(newValue)
                        index = held.count - 1
                    }
                }
            }
        }

        public var affectsListeningHistory: Bool {
            get { return isListened }
            set { isListened = newValue }
        }

        private func place(_ added: [MusicPlayer.Queue.Entry], _ position: EntryInsertionPosition) {
            changed {
                switch position {
                case .afterCurrentEntry:
                    held.insert(contentsOf: added, at: index.map { min($0 + 1, held.count) } ?? 0)
                case .tail:
                    held.append(contentsOf: added)
                }
                if index == nil && !held.isEmpty { index = 0 }
            }
        }

        public func insert<S, PlayableMusicItemType>(
            _ playableItems: S, position: MusicPlayer.Queue.EntryInsertionPosition
        ) async throws
        where S: Sequence, PlayableMusicItemType: PlayableMusicItem, PlayableMusicItemType == S.Element {
            place(playableItems.map { MusicPlayer.Queue.Entry($0) }, position)
        }

        public func insert<S>(
            _ entries: S, position: MusicPlayer.Queue.EntryInsertionPosition
        ) async throws where S: Sequence, S.Element == MusicPlayer.Queue.Entry {
            place(Array(entries), position)
        }

        public func insert<PlayableMusicItemType>(
            _ playableItem: PlayableMusicItemType, position: MusicPlayer.Queue.EntryInsertionPosition
        ) async throws where PlayableMusicItemType: PlayableMusicItem {
            place([MusicPlayer.Queue.Entry(playableItem)], position)
        }

        public func insert(
            _ entry: MusicPlayer.Queue.Entry, position: MusicPlayer.Queue.EntryInsertionPosition
        ) async throws {
            place([entry], position)
        }

        public var objectWillChange: AnyPublisher<Void, Never> { return changes.eraseToAnyPublisher() }
    }
}

extension MusicPlayer.Queue: Equatable {
    public static func == (a: MusicPlayer.Queue, b: MusicPlayer.Queue) -> Bool { return a === b }
}

extension MusicPlayer.Queue: Hashable {
    public func hash(into hasher: inout Hasher) { hasher.combine(ObjectIdentifier(self)) }
}

extension MusicPlayer.Queue: Observable {}

extension MusicPlayer.Queue {
    public enum EntryInsertionPosition: Sendable {
        case afterCurrentEntry
        case tail
    }
}

extension MusicPlayer.Queue {
    public struct Entry: Equatable, Hashable, Identifiable, CustomStringConvertible {
        private let playable: any PlayableMusicItem

        public init(
            _ playableMusicItem: any PlayableMusicItem, startTime: TimeInterval? = nil, endTime: TimeInterval? = nil
        ) {
            playable = playableMusicItem
            id = UUID().uuidString
            self.startTime = startTime
            self.endTime = endTime
        }

        public let id: String

        public var title: String {
            if let song = playable as? Song { return song.title }
            if let video = playable as? MusicVideo { return video.title }
            if let track = playable as? Track { return track.title }
            if let album = playable as? Album { return album.title }
            if let playlist = playable as? Playlist { return playlist.name }
            if let entry = playable as? Playlist.Entry { return entry.title }
            if let station = playable as? Station { return station.name }
            return ""
        }

        public var subtitle: String? {
            if let song = playable as? Song { return song.artistName }
            if let video = playable as? MusicVideo { return video.artistName }
            if let track = playable as? Track { return track.artistName }
            if let album = playable as? Album { return album.artistName }
            if let playlist = playable as? Playlist { return playlist.curatorName }
            if let entry = playable as? Playlist.Entry { return entry.artistName }
            return nil
        }

        public var artwork: Artwork? {
            if let song = playable as? Song { return song.artwork }
            if let video = playable as? MusicVideo { return video.artwork }
            if let track = playable as? Track { return track.artwork }
            if let album = playable as? Album { return album.artwork }
            if let playlist = playable as? Playlist { return playlist.artwork }
            if let entry = playable as? Playlist.Entry { return entry.artwork }
            if let station = playable as? Station { return station.artwork }
            return nil
        }

        public var item: MusicPlayer.Queue.Entry.Item? {
            if let song = playable as? Song { return .song(song) }
            if let video = playable as? MusicVideo { return .musicVideo(video) }
            if let track = playable as? Track {
                switch track {
                case .song(let song): return .song(song)
                case .musicVideo(let video): return .musicVideo(video)
                }
            }
            return nil
        }

        /// What was given that is not yet one song or video, until the player would look into it.
        public var transientItem: (any PlayableMusicItem)? { return item == nil ? playable : nil }

        public var isTransient: Bool { return item == nil }

        public var startTime: TimeInterval?
        public var endTime: TimeInterval?

        public var description: String { return "Entry(\(id), \(title))" }

        public static func == (a: Entry, b: Entry) -> Bool { return a.id == b.id }
        public func hash(into hasher: inout Hasher) { hasher.combine(id) }
    }
}

extension ApplicationMusicPlayer {
    public class Queue: MusicPlayer.Queue {
        public required init<S, PlayableMusicItemType>(
            for playableItems: S, startingAt startPlayableItem: S.Element? = nil
        ) where S: Sequence, PlayableMusicItemType: PlayableMusicItem, PlayableMusicItemType == S.Element {
            super.init(for: playableItems, startingAt: startPlayableItem)
        }

        public required init<S>(
            _ entries: S, startingAt startEntry: S.Element? = nil
        ) where S: Sequence, S.Element == MusicPlayer.Queue.Entry {
            super.init(entries, startingAt: startEntry)
        }

        public required init(arrayLiteral elements: any PlayableMusicItem...) {
            super.init(entries: elements.map { MusicPlayer.Queue.Entry($0) }, start: nil)
        }

        public required init(album: Album, startingAt startTrack: Track) {
            super.init(album: album, startingAt: startTrack)
        }

        public required init(playlist: Playlist, startingAt startPlaylistEntry: Playlist.Entry) {
            super.init(playlist: playlist, startingAt: startPlaylistEntry)
        }

        override init(entries: [MusicPlayer.Queue.Entry], start: MusicPlayer.Queue.Entry?) {
            super.init(entries: entries, start: start)
        }

        public var entries: ApplicationMusicPlayer.Queue.Entries {
            get { return Entries(held) }
            set { held = newValue.list }
        }
    }
}

extension ApplicationMusicPlayer.Queue {
    public struct Entries: Equatable, Hashable, Sequence, Collection, BidirectionalCollection, RandomAccessCollection,
        MutableCollection, RangeReplaceableCollection, ExpressibleByArrayLiteral
    {
        public typealias Element = MusicPlayer.Queue.Entry
        public typealias Index = Int
        public typealias SubSequence = ArraySlice<MusicPlayer.Queue.Entry>
        public typealias Indices = Range<Int>
        public typealias Iterator = IndexingIterator<ApplicationMusicPlayer.Queue.Entries>
        public typealias ArrayLiteralElement = MusicPlayer.Queue.Entry

        fileprivate var list: [MusicPlayer.Queue.Entry]

        fileprivate init(_ list: [MusicPlayer.Queue.Entry]) { self.list = list }
        public init() { list = [] }
        public init(arrayLiteral elements: MusicPlayer.Queue.Entry...) { list = elements }

        public __consuming func makeIterator() -> Iterator { return IndexingIterator(_elements: self) }
        public var startIndex: Index { return list.startIndex }
        public var endIndex: Index { return list.endIndex }
        public var indices: Indices { return list.indices }
        public func index(_ i: Index, offsetBy distance: Int) -> Index { return i + distance }
        public func index(_ i: Index, offsetBy distance: Int, limitedBy limit: Index) -> Index? {
            return list.index(i, offsetBy: distance, limitedBy: limit)
        }
        public func index(after i: Index) -> Index { return i + 1 }
        public func formIndex(after i: inout Index) { i += 1 }
        public func distance(from start: Index, to end: Index) -> Int { return end - start }
        public subscript(bounds: Range<Index>) -> SubSequence {
            get { return list[bounds] }
            set { list[bounds] = newValue }
        }
        public subscript(position: Index) -> Element {
            get { return list[position] }
            set { list[position] = newValue }
        }
        public func index(before i: Index) -> Index { return i - 1 }
        public func formIndex(before i: inout Index) { i -= 1 }
        public mutating func replaceSubrange<C>(
            _ subrange: Range<Index>, with newElements: C
        ) where C: Collection, C.Element == MusicPlayer.Queue.Entry {
            list.replaceSubrange(subrange, with: newElements)
        }
    }
}
