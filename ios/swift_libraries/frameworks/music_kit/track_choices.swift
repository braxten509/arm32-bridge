// MusicKit's answers that are one of several kinds of item.
//
// Used by programs that import MusicKit. Uses the decoded values of `item_values.swift`.
// Made from Apple's declared names by the writer's script.
//
// Main parts, in order: Track, then Playlist.Entry.Item, then MusicPlayer.Queue.Entry.Item.

import Foundation

public enum Track: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    case song(Song)
    case musicVideo(MusicVideo)

    public var id: MusicItemID {
        switch self {
        case .song(let item): return item.id
        case .musicVideo(let item): return item.id
        }
    }

    public var artwork: Artwork? {
        switch self {
        case .song(let item): return item.artwork
        case .musicVideo(let item): return item.artwork
        }
    }

    public var albumTitle: String? {
        switch self {
        case .song(let item): return item.albumTitle
        case .musicVideo(let item): return item.albumTitle
        }
    }

    public var artistName: String {
        switch self {
        case .song(let item): return item.artistName
        case .musicVideo(let item): return item.artistName
        }
    }

    public var artistURL: URL? {
        switch self {
        case .song(let item): return item.artistURL
        case .musicVideo(let item): return item.artistURL
        }
    }

    public var contentRating: ContentRating? {
        switch self {
        case .song(let item): return item.contentRating
        case .musicVideo(let item): return item.contentRating
        }
    }

    @_alwaysEmitIntoClient public var discNumber: Int? {
        switch self {
        case .song(let item): return item.discNumber
        case .musicVideo: return nil
        }
    }

    public var duration: TimeInterval? {
        switch self {
        case .song(let item): return item.duration
        case .musicVideo(let item): return item.duration
        }
    }

    public var editorialNotes: EditorialNotes? {
        switch self {
        case .song(let item): return item.editorialNotes
        case .musicVideo(let item): return item.editorialNotes
        }
    }

    public var endTime: TimeInterval? {
        switch self {
        case .song(let item): return item.endTime
        case .musicVideo(let item): return item.endTime
        }
    }

    public var genreNames: [String] {
        switch self {
        case .song(let item): return item.genreNames
        case .musicVideo(let item): return item.genreNames
        }
    }

    public var lastPlayedDate: Date? {
        switch self {
        case .song(let item): return item.lastPlayedDate
        case .musicVideo(let item): return item.lastPlayedDate
        }
    }

    public var libraryAddedDate: Date? {
        switch self {
        case .song(let item): return item.libraryAddedDate
        case .musicVideo(let item): return item.libraryAddedDate
        }
    }

    public var isrc: String? {
        switch self {
        case .song(let item): return item.isrc
        case .musicVideo(let item): return item.isrc
        }
    }

    public var playCount: Int? {
        switch self {
        case .song(let item): return item.playCount
        case .musicVideo(let item): return item.playCount
        }
    }

    public var playParameters: PlayParameters? {
        switch self {
        case .song(let item): return item.playParameters
        case .musicVideo(let item): return item.playParameters
        }
    }

    public var previewAssets: [PreviewAsset]? {
        switch self {
        case .song(let item): return item.previewAssets
        case .musicVideo(let item): return item.previewAssets
        }
    }

    public var releaseDate: Date? {
        switch self {
        case .song(let item): return item.releaseDate
        case .musicVideo(let item): return item.releaseDate
        }
    }

    public var startTime: TimeInterval? {
        switch self {
        case .song(let item): return item.startTime
        case .musicVideo(let item): return item.startTime
        }
    }

    public var title: String {
        switch self {
        case .song(let item): return item.title
        case .musicVideo(let item): return item.title
        }
    }

    public var trackNumber: Int? {
        switch self {
        case .song(let item): return item.trackNumber
        case .musicVideo(let item): return item.trackNumber
        }
    }

    public var url: URL? {
        switch self {
        case .song(let item): return item.url
        case .musicVideo(let item): return item.url
        }
    }

    public var workName: String? {
        switch self {
        case .song(let item): return item.workName
        case .musicVideo(let item): return item.workName
        }
    }

    public var albums: MusicItemCollection<Album>? {
        switch self {
        case .song(let item): return item.albums
        case .musicVideo(let item): return item.albums
        }
    }

    public var artists: MusicItemCollection<Artist>? {
        switch self {
        case .song(let item): return item.artists
        case .musicVideo(let item): return item.artists
        }
    }

    public var genres: MusicItemCollection<Genre>? {
        switch self {
        case .song(let item): return item.genres
        case .musicVideo(let item): return item.genres
        }
    }
}

extension Track: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        switch values.type {
        case "songs", "library-songs": self = .song(try Song(from: decoder))
        case "music-videos", "library-music-videos": self = .musicVideo(try MusicVideo(from: decoder))
        default:
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "Unknown item type \(values.type)"))
        }
    }

    public func encode(to encoder: any Encoder) throws {
        switch self {
        case .song(let item): try item.encode(to: encoder)
        case .musicVideo(let item): try item.encode(to: encoder)
        }
    }
}

extension Track: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        switch self {
        case .song(let item): return "Track.song(\(item))"
        case .musicVideo(let item): return "Track.musicVideo(\(item))"
        }
    }
    public var debugDescription: String { return description }
}

extension Track: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<Track, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try itemValues.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<Track, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try itemValues.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<Track, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try itemValues.decodedRelated(property.name) }
    }
}

extension Track {
    var itemValues: ItemValues {
        switch self {
        case .song(let item): return item.values
        case .musicVideo(let item): return item.values
        }
    }
}

extension Track: PlayableMusicItem {}
extension Track: MusicLibraryAddable {}
extension Track: MusicPlaylistAddable {}
extension Track: MusicLibraryRequestable {
    public typealias LibraryFilter = LibraryTrackFilter
    public typealias LibrarySortProperties = LibraryTrackSortProperties
}
extension Track: MusicRecentlyPlayedRequestable {}

extension Playlist.Entry {
    public enum Item: MusicItem, Equatable, Hashable, Identifiable, Sendable {
        case musicVideo(MusicVideo)
        case song(Song)

        public var id: MusicItemID {
            switch self {
            case .musicVideo(let item): return item.id
            case .song(let item): return item.id
            }
        }

        public var artwork: Artwork? {
            switch self {
            case .musicVideo(let item): return item.artwork
            case .song(let item): return item.artwork
            }
        }

        public var albumTitle: String? {
            switch self {
            case .musicVideo(let item): return item.albumTitle
            case .song(let item): return item.albumTitle
            }
        }

        public var artistName: String {
            switch self {
            case .musicVideo(let item): return item.artistName
            case .song(let item): return item.artistName
            }
        }

        public var artistURL: URL? {
            switch self {
            case .musicVideo(let item): return item.artistURL
            case .song(let item): return item.artistURL
            }
        }

        public var contentRating: ContentRating? {
            switch self {
            case .musicVideo(let item): return item.contentRating
            case .song(let item): return item.contentRating
            }
        }

        public var duration: TimeInterval? {
            switch self {
            case .musicVideo(let item): return item.duration
            case .song(let item): return item.duration
            }
        }

        public var editorialNotes: EditorialNotes? {
            switch self {
            case .musicVideo(let item): return item.editorialNotes
            case .song(let item): return item.editorialNotes
            }
        }

        public var genreNames: [String] {
            switch self {
            case .musicVideo(let item): return item.genreNames
            case .song(let item): return item.genreNames
            }
        }

        public var lastPlayedDate: Date? {
            switch self {
            case .musicVideo(let item): return item.lastPlayedDate
            case .song(let item): return item.lastPlayedDate
            }
        }

        public var libraryAddedDate: Date? {
            switch self {
            case .musicVideo(let item): return item.libraryAddedDate
            case .song(let item): return item.libraryAddedDate
            }
        }

        public var isrc: String? {
            switch self {
            case .musicVideo(let item): return item.isrc
            case .song(let item): return item.isrc
            }
        }

        public var playCount: Int? {
            switch self {
            case .musicVideo(let item): return item.playCount
            case .song(let item): return item.playCount
            }
        }

        public var playParameters: PlayParameters? {
            switch self {
            case .musicVideo(let item): return item.playParameters
            case .song(let item): return item.playParameters
            }
        }

        public var previewAssets: [PreviewAsset]? {
            switch self {
            case .musicVideo(let item): return item.previewAssets
            case .song(let item): return item.previewAssets
            }
        }

        public var releaseDate: Date? {
            switch self {
            case .musicVideo(let item): return item.releaseDate
            case .song(let item): return item.releaseDate
            }
        }

        public var title: String {
            switch self {
            case .musicVideo(let item): return item.title
            case .song(let item): return item.title
            }
        }

        public var url: URL? {
            switch self {
            case .musicVideo(let item): return item.url
            case .song(let item): return item.url
            }
        }
    }
}

extension Playlist.Entry.Item: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        switch values.type {
        case "music-videos", "library-music-videos": self = .musicVideo(try MusicVideo(from: decoder))
        case "songs", "library-songs": self = .song(try Song(from: decoder))
        default:
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "Unknown item type \(values.type)"))
        }
    }

    public func encode(to encoder: any Encoder) throws {
        switch self {
        case .musicVideo(let item): try item.encode(to: encoder)
        case .song(let item): try item.encode(to: encoder)
        }
    }
}

extension Playlist.Entry.Item: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        switch self {
        case .musicVideo(let item): return "Item.musicVideo(\(item))"
        case .song(let item): return "Item.song(\(item))"
        }
    }
    public var debugDescription: String { return description }
}

extension Playlist.Entry.Item: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<Playlist.Entry.Item, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try itemValues.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<Playlist.Entry.Item, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try itemValues.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<Playlist.Entry.Item, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try itemValues.decodedRelated(property.name) }
    }
}

extension Playlist.Entry.Item {
    var itemValues: ItemValues {
        switch self {
        case .musicVideo(let item): return item.values
        case .song(let item): return item.values
        }
    }
}

extension Playlist.Entry.Item: PlayableMusicItem {}

extension MusicPlayer.Queue.Entry {
    public enum Item: MusicItem, Equatable, Hashable, Identifiable, Sendable {
        case song(Song)
        case musicVideo(MusicVideo)

        public var id: MusicItemID {
            switch self {
            case .song(let item): return item.id
            case .musicVideo(let item): return item.id
            }
        }

        public var playParameters: PlayParameters? {
            switch self {
            case .song(let item): return item.playParameters
            case .musicVideo(let item): return item.playParameters
            }
        }
    }
}

extension MusicPlayer.Queue.Entry.Item: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        switch values.type {
        case "songs", "library-songs": self = .song(try Song(from: decoder))
        case "music-videos", "library-music-videos": self = .musicVideo(try MusicVideo(from: decoder))
        default:
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "Unknown item type \(values.type)"))
        }
    }

    public func encode(to encoder: any Encoder) throws {
        switch self {
        case .song(let item): try item.encode(to: encoder)
        case .musicVideo(let item): try item.encode(to: encoder)
        }
    }
}

extension MusicPlayer.Queue.Entry.Item: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        switch self {
        case .song(let item): return "Item.song(\(item))"
        case .musicVideo(let item): return "Item.musicVideo(\(item))"
        }
    }
    public var debugDescription: String { return description }
}

extension MusicPlayer.Queue.Entry.Item: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<MusicPlayer.Queue.Entry.Item, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try itemValues.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<MusicPlayer.Queue.Entry.Item, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try itemValues.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<MusicPlayer.Queue.Entry.Item, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try itemValues.decodedRelated(property.name) }
    }
}

extension MusicPlayer.Queue.Entry.Item {
    var itemValues: ItemValues {
        switch self {
        case .song(let item): return item.values
        case .musicVideo(let item): return item.values
        }
    }
}

extension MusicPlayer.Queue.Entry.Item: PlayableMusicItem {}
