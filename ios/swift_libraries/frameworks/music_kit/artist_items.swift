// MusicKit's Artist and Genre items.
//
// Used by programs that import MusicKit. Uses the decoded values of `item_values.swift`.
// Made from Apple's declared names by the writer's script.
//
// Main parts, in order: Artist, then Genre.

import Foundation

public struct Artist: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    public let id: MusicItemID
    let values: ItemValues

    @_alwaysEmitIntoClient public var artwork: Artwork? {
        return try? self[property: .artwork]
    }
    public var editorialNotes: EditorialNotes? { return values.attribute("editorialNotes") }
    public var genreNames: [String]? { return values.attribute("genreNames") }
    public var libraryAddedDate: Date? { return values.attribute("dateAdded") }
    public var name: String { return values.attribute("name") ?? "" }
    public var url: URL? { return values.attribute("url") }
    public var albums: MusicItemCollection<Album>? { return values.related("albums") }
    public var genres: MusicItemCollection<Genre>? { return values.related("genres") }
    public var musicVideos: MusicItemCollection<MusicVideo>? { return values.related("musicVideos") }
    public var playlists: MusicItemCollection<Playlist>? { return values.related("playlists") }
    public var station: Station? { return values.single("station") }
    public var appearsOnAlbums: MusicItemCollection<Album>? { return values.related("appearsOnAlbums") }
    public var compilationAlbums: MusicItemCollection<Album>? { return values.related("compilationAlbums") }
    public var featuredAlbums: MusicItemCollection<Album>? { return values.related("featuredAlbums") }
    public var featuredPlaylists: MusicItemCollection<Playlist>? { return values.related("featuredPlaylists") }
    public var fullAlbums: MusicItemCollection<Album>? { return values.related("fullAlbums") }
    public var latestRelease: Album? { return values.single("latestRelease") }
    public var liveAlbums: MusicItemCollection<Album>? { return values.related("liveAlbums") }
    public var similarArtists: MusicItemCollection<Artist>? { return values.related("similarArtists") }
    public var singles: MusicItemCollection<Album>? { return values.related("singles") }
    public var topMusicVideos: MusicItemCollection<MusicVideo>? { return values.related("topMusicVideos") }
    public var topSongs: MusicItemCollection<Song>? { return values.related("topSongs") }
}

extension Artist: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<Artist, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<Artist, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<Artist, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try values.decodedRelated(property.name) }
    }
}

extension PartialMusicProperty where Root == Artist {
    @_alwaysEmitIntoClient internal static var artwork: MusicAttributeProperty<Artist, Artwork> {
        return MusicAttributeProperty("artwork")
    }
    public static var albums: MusicRelationshipProperty<Artist, Album> {
        return MusicRelationshipProperty<Artist, Album>("albums")
    }
    public static var genres: MusicRelationshipProperty<Artist, Genre> {
        return MusicRelationshipProperty<Artist, Genre>("genres")
    }
    public static var musicVideos: MusicRelationshipProperty<Artist, MusicVideo> {
        return MusicRelationshipProperty<Artist, MusicVideo>("musicVideos")
    }
    public static var playlists: MusicRelationshipProperty<Artist, Playlist> {
        return MusicRelationshipProperty<Artist, Playlist>("playlists")
    }
    public static var station: MusicRelationshipProperty<Artist, Station> {
        return MusicRelationshipProperty<Artist, Station>("station")
    }
    public static var appearsOnAlbums: MusicRelationshipProperty<Artist, Album> {
        return MusicRelationshipProperty<Artist, Album>("appearsOnAlbums")
    }
    public static var compilationAlbums: MusicRelationshipProperty<Artist, Album> {
        return MusicRelationshipProperty<Artist, Album>("compilationAlbums")
    }
    public static var featuredAlbums: MusicRelationshipProperty<Artist, Album> {
        return MusicRelationshipProperty<Artist, Album>("featuredAlbums")
    }
    public static var featuredPlaylists: MusicRelationshipProperty<Artist, Playlist> {
        return MusicRelationshipProperty<Artist, Playlist>("featuredPlaylists")
    }
    public static var fullAlbums: MusicRelationshipProperty<Artist, Album> {
        return MusicRelationshipProperty<Artist, Album>("fullAlbums")
    }
    public static var latestRelease: MusicRelationshipProperty<Artist, Album> {
        return MusicRelationshipProperty<Artist, Album>("latestRelease")
    }
    public static var liveAlbums: MusicRelationshipProperty<Artist, Album> {
        return MusicRelationshipProperty<Artist, Album>("liveAlbums")
    }
    public static var similarArtists: MusicRelationshipProperty<Artist, Artist> {
        return MusicRelationshipProperty<Artist, Artist>("similarArtists")
    }
    public static var singles: MusicRelationshipProperty<Artist, Album> {
        return MusicRelationshipProperty<Artist, Album>("singles")
    }
    public static var topMusicVideos: MusicRelationshipProperty<Artist, MusicVideo> {
        return MusicRelationshipProperty<Artist, MusicVideo>("topMusicVideos")
    }
    public static var topSongs: MusicRelationshipProperty<Artist, Song> {
        return MusicRelationshipProperty<Artist, Song>("topSongs")
    }
}

extension Artist: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        (id, self.values) = (MusicItemID(values.id), values)
    }

    public func encode(to encoder: any Encoder) throws { try values.encode(to: encoder) }
}

extension Artist: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "Artist(id: " + id.rawValue.debugDescription + ", name: " + name.debugDescription + ")"
    }
    public var debugDescription: String { return description }
}

extension Artist: MusicCatalogSearchable {}
extension Artist: FilterableMusicItem {
    public typealias FilterType = ArtistFilter
}
extension Artist: MusicLibraryRequestable {
    public typealias LibraryFilter = LibraryArtistFilter
    public typealias LibrarySortProperties = LibraryArtistSortProperties
}
extension Artist: MusicLibrarySectionRequestable {}
extension Artist: MusicLibrarySearchable {}

public struct Genre: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    public let id: MusicItemID
    let values: ItemValues

    public var name: String { return values.attribute("name") ?? "" }
    public var parent: Genre? { return values.attribute("parent") }
    public var libraryAddedDate: Date? { return values.attribute("dateAdded") }
}

extension Genre: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<Genre, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<Genre, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<Genre, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try values.decodedRelated(property.name) }
    }
}

extension Genre: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        (id, self.values) = (MusicItemID(values.id), values)
    }

    public func encode(to encoder: any Encoder) throws { try values.encode(to: encoder) }
}

extension Genre: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "Genre(id: " + id.rawValue.debugDescription + ", name: " + name.debugDescription + ")"
    }
    public var debugDescription: String { return description }
}

extension Genre: FilterableMusicItem {
    public typealias FilterType = GenreFilter
}
extension Genre: MusicCatalogTopLevelResourceRequesting {}
extension Genre: MusicLibraryRequestable {
    public typealias LibraryFilter = LibraryGenreFilter
    public typealias LibrarySortProperties = LibraryGenreSortProperties
}
extension Genre: MusicLibrarySectionRequestable {}
