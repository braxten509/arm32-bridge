// MusicKit's answers that are one of several kinds of item.
//
// Used by programs that import MusicKit. Uses the decoded values of `item_values.swift`.
// Made from Apple's declared names by the writer's script.
//
// Main parts, in order: RecentlyPlayedMusicItem, then MusicPersonalRecommendation.Item.

import Foundation

public enum RecentlyPlayedMusicItem: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    case album(Album)
    case playlist(Playlist)
    case station(Station)

    public var id: MusicItemID {
        switch self {
        case .album(let item): return item.id
        case .playlist(let item): return item.id
        case .station(let item): return item.id
        }
    }

    public var artwork: Artwork? {
        switch self {
        case .album(let item): return item.artwork
        case .playlist(let item): return item.artwork
        case .station(let item): return item.artwork
        }
    }

    public var playParameters: PlayParameters? {
        switch self {
        case .album(let item): return item.playParameters
        case .playlist(let item): return item.playParameters
        case .station(let item): return item.playParameters
        }
    }

    public var title: String {
        switch self {
        case .album(let item): return item.title
        case .playlist(let item): return item.name
        case .station(let item): return item.name
        }
    }

    public var subtitle: String? {
        switch self {
        case .album(let item): return item.artistName
        case .playlist(let item): return item.curatorName
        case .station: return nil
        }
    }
}

extension RecentlyPlayedMusicItem: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        switch values.type {
        case "albums", "library-albums": self = .album(try Album(from: decoder))
        case "playlists", "library-playlists": self = .playlist(try Playlist(from: decoder))
        case "stations", "library-stations": self = .station(try Station(from: decoder))
        default:
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "Unknown item type \(values.type)"))
        }
    }

    public func encode(to encoder: any Encoder) throws {
        switch self {
        case .album(let item): try item.encode(to: encoder)
        case .playlist(let item): try item.encode(to: encoder)
        case .station(let item): try item.encode(to: encoder)
        }
    }
}

extension RecentlyPlayedMusicItem: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        switch self {
        case .album(let item): return "RecentlyPlayedMusicItem.album(\(item))"
        case .playlist(let item): return "RecentlyPlayedMusicItem.playlist(\(item))"
        case .station(let item): return "RecentlyPlayedMusicItem.station(\(item))"
        }
    }
    public var debugDescription: String { return description }
}

extension RecentlyPlayedMusicItem: PlayableMusicItem {}
extension RecentlyPlayedMusicItem: MusicRecentlyPlayedRequestable {}

extension MusicPersonalRecommendation {
    public enum Item: MusicItem, Equatable, Hashable, Identifiable, Sendable {
        case album(Album)
        case playlist(Playlist)
        case station(Station)

        public var id: MusicItemID {
            switch self {
            case .album(let item): return item.id
            case .playlist(let item): return item.id
            case .station(let item): return item.id
            }
        }

        public var artwork: Artwork? {
            switch self {
            case .album(let item): return item.artwork
            case .playlist(let item): return item.artwork
            case .station(let item): return item.artwork
            }
        }

        public var title: String {
            switch self {
            case .album(let item): return item.title
            case .playlist(let item): return item.name
            case .station(let item): return item.name
            }
        }

        public var subtitle: String? {
            switch self {
            case .album(let item): return item.artistName
            case .playlist(let item): return item.curatorName
            case .station: return nil
            }
        }
    }
}

extension MusicPersonalRecommendation.Item: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        switch values.type {
        case "albums", "library-albums": self = .album(try Album(from: decoder))
        case "playlists", "library-playlists": self = .playlist(try Playlist(from: decoder))
        case "stations", "library-stations": self = .station(try Station(from: decoder))
        default:
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "Unknown item type \(values.type)"))
        }
    }

    public func encode(to encoder: any Encoder) throws {
        switch self {
        case .album(let item): try item.encode(to: encoder)
        case .playlist(let item): try item.encode(to: encoder)
        case .station(let item): try item.encode(to: encoder)
        }
    }
}

extension MusicPersonalRecommendation.Item: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        switch self {
        case .album(let item): return "Item.album(\(item))"
        case .playlist(let item): return "Item.playlist(\(item))"
        case .station(let item): return "Item.station(\(item))"
        }
    }
    public var debugDescription: String { return description }
}
