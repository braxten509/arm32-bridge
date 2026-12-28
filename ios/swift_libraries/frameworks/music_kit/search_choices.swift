// MusicKit's answers that are one of several kinds of item.
//
// Used by programs that import MusicKit. Uses the decoded values of `item_values.swift`.
// Made from Apple's declared names by the writer's script.
//
// Main parts, in order: MusicCatalogSearchResponse.TopResult, then MusicLibrarySearchResponse.TopResult.

import Foundation

extension MusicCatalogSearchResponse {
    public enum TopResult: MusicItem, Equatable, Hashable, Identifiable, Sendable {
        case album(Album)
        case artist(Artist)
        case curator(Curator)
        case musicVideo(MusicVideo)
        case playlist(Playlist)
        case radioShow(RadioShow)
        case recordLabel(RecordLabel)
        case song(Song)
        case station(Station)

        public var id: MusicItemID {
            switch self {
            case .album(let item): return item.id
            case .artist(let item): return item.id
            case .curator(let item): return item.id
            case .musicVideo(let item): return item.id
            case .playlist(let item): return item.id
            case .radioShow(let item): return item.id
            case .recordLabel(let item): return item.id
            case .song(let item): return item.id
            case .station(let item): return item.id
            }
        }

        public var artwork: Artwork? {
            switch self {
            case .album(let item): return item.artwork
            case .artist(let item): return item.artwork
            case .curator(let item): return item.artwork
            case .musicVideo(let item): return item.artwork
            case .playlist(let item): return item.artwork
            case .radioShow(let item): return item.artwork
            case .recordLabel(let item): return item.artwork
            case .song(let item): return item.artwork
            case .station(let item): return item.artwork
            }
        }

        public var title: String {
            switch self {
            case .album(let item): return item.title
            case .artist(let item): return item.name
            case .curator(let item): return item.name
            case .musicVideo(let item): return item.title
            case .playlist(let item): return item.name
            case .radioShow(let item): return item.name
            case .recordLabel(let item): return item.name
            case .song(let item): return item.title
            case .station(let item): return item.name
            }
        }
    }
}

extension MusicCatalogSearchResponse.TopResult: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        switch values.type {
        case "albums", "library-albums": self = .album(try Album(from: decoder))
        case "artists", "library-artists": self = .artist(try Artist(from: decoder))
        case "curators", "library-curators": self = .curator(try Curator(from: decoder))
        case "music-videos", "library-music-videos": self = .musicVideo(try MusicVideo(from: decoder))
        case "playlists", "library-playlists": self = .playlist(try Playlist(from: decoder))
        case "radio-shows", "library-radio-shows": self = .radioShow(try RadioShow(from: decoder))
        case "record-labels", "library-record-labels": self = .recordLabel(try RecordLabel(from: decoder))
        case "songs", "library-songs": self = .song(try Song(from: decoder))
        case "stations", "library-stations": self = .station(try Station(from: decoder))
        default:
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "Unknown item type \(values.type)"))
        }
    }

    public func encode(to encoder: any Encoder) throws {
        switch self {
        case .album(let item): try item.encode(to: encoder)
        case .artist(let item): try item.encode(to: encoder)
        case .curator(let item): try item.encode(to: encoder)
        case .musicVideo(let item): try item.encode(to: encoder)
        case .playlist(let item): try item.encode(to: encoder)
        case .radioShow(let item): try item.encode(to: encoder)
        case .recordLabel(let item): try item.encode(to: encoder)
        case .song(let item): try item.encode(to: encoder)
        case .station(let item): try item.encode(to: encoder)
        }
    }
}

extension MusicCatalogSearchResponse.TopResult: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        switch self {
        case .album(let item): return "TopResult.album(\(item))"
        case .artist(let item): return "TopResult.artist(\(item))"
        case .curator(let item): return "TopResult.curator(\(item))"
        case .musicVideo(let item): return "TopResult.musicVideo(\(item))"
        case .playlist(let item): return "TopResult.playlist(\(item))"
        case .radioShow(let item): return "TopResult.radioShow(\(item))"
        case .recordLabel(let item): return "TopResult.recordLabel(\(item))"
        case .song(let item): return "TopResult.song(\(item))"
        case .station(let item): return "TopResult.station(\(item))"
        }
    }
    public var debugDescription: String { return description }
}

extension MusicLibrarySearchResponse {
    public enum TopResult: MusicItem, Equatable, Hashable, Identifiable, Sendable {
        case album(Album)
        case artist(Artist)
        case musicVideo(MusicVideo)
        case playlist(Playlist)
        case song(Song)

        public var id: MusicItemID {
            switch self {
            case .album(let item): return item.id
            case .artist(let item): return item.id
            case .musicVideo(let item): return item.id
            case .playlist(let item): return item.id
            case .song(let item): return item.id
            }
        }

        public var artwork: Artwork? {
            switch self {
            case .album(let item): return item.artwork
            case .artist(let item): return item.artwork
            case .musicVideo(let item): return item.artwork
            case .playlist(let item): return item.artwork
            case .song(let item): return item.artwork
            }
        }

        public var title: String {
            switch self {
            case .album(let item): return item.title
            case .artist(let item): return item.name
            case .musicVideo(let item): return item.title
            case .playlist(let item): return item.name
            case .song(let item): return item.title
            }
        }
    }
}

extension MusicLibrarySearchResponse.TopResult: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        switch values.type {
        case "albums", "library-albums": self = .album(try Album(from: decoder))
        case "artists", "library-artists": self = .artist(try Artist(from: decoder))
        case "music-videos", "library-music-videos": self = .musicVideo(try MusicVideo(from: decoder))
        case "playlists", "library-playlists": self = .playlist(try Playlist(from: decoder))
        case "songs", "library-songs": self = .song(try Song(from: decoder))
        default:
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "Unknown item type \(values.type)"))
        }
    }

    public func encode(to encoder: any Encoder) throws {
        switch self {
        case .album(let item): try item.encode(to: encoder)
        case .artist(let item): try item.encode(to: encoder)
        case .musicVideo(let item): try item.encode(to: encoder)
        case .playlist(let item): try item.encode(to: encoder)
        case .song(let item): try item.encode(to: encoder)
        }
    }
}

extension MusicLibrarySearchResponse.TopResult: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        switch self {
        case .album(let item): return "TopResult.album(\(item))"
        case .artist(let item): return "TopResult.artist(\(item))"
        case .musicVideo(let item): return "TopResult.musicVideo(\(item))"
        case .playlist(let item): return "TopResult.playlist(\(item))"
        case .song(let item): return "TopResult.song(\(item))"
        }
    }
    public var debugDescription: String { return description }
}
