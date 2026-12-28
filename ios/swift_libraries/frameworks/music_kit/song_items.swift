// MusicKit's Song and Station items.
//
// Used by programs that import MusicKit. Uses the decoded values of `item_values.swift`.
// Made from Apple's declared names by the writer's script.
//
// Main parts, in order: Song, then Station.

import Foundation

public struct Song: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    public let id: MusicItemID
    let values: ItemValues

    public var artwork: Artwork? { return values.attribute("artwork") }
    public var albumTitle: String? { return values.attribute("albumName") }
    public var artistName: String { return values.attribute("artistName") ?? "" }
    public var artistURL: URL? { return values.attribute("artistUrl") }
    public var attribution: String? { return values.attribute("attribution") }
    public var audioVariants: [AudioVariant]? { return values.attribute("audioVariants") }
    public var composerName: String? { return values.attribute("composerName") }
    public var contentRating: ContentRating? { return values.attribute("contentRating") }
    public var discNumber: Int? { return values.attribute("discNumber") }
    public var duration: TimeInterval? { return values.seconds }
    public var editorialNotes: EditorialNotes? { return values.attribute("editorialNotes") }
    public var endTime: TimeInterval? { return values.attribute("endTime") }
    public var genreNames: [String] { return values.attribute("genreNames") ?? [] }
    public var hasLyrics: Bool { return values.attribute("hasLyrics") ?? false }
    public var isAppleDigitalMaster: Bool? { return values.attribute("isMasteredForItunes") }
    public var isrc: String? { return values.attribute("isrc") }
    public var lastPlayedDate: Date? { return values.attribute("lastPlayedDate") }
    public var libraryAddedDate: Date? { return values.attribute("dateAdded") }
    public var movementCount: Int? { return values.attribute("movementCount") }
    public var movementName: String? { return values.attribute("movementName") }
    public var movementNumber: Int? { return values.attribute("movementNumber") }
    public var playCount: Int? { return values.attribute("playCount") }
    public var playParameters: PlayParameters? { return values.attribute("playParams") }
    public var previewAssets: [PreviewAsset]? { return values.attribute("previews") }
    public var releaseDate: Date? { return values.attribute("releaseDate") }
    public var startTime: TimeInterval? { return values.attribute("startTime") }
    public var title: String { return values.attribute("name") ?? "" }
    public var trackNumber: Int? { return values.attribute("trackNumber") }
    public var url: URL? { return values.attribute("url") }
    public var workName: String? { return values.attribute("workName") }
    public var albums: MusicItemCollection<Album>? { return values.related("albums") }
    public var artists: MusicItemCollection<Artist>? { return values.related("artists") }
    public var genres: MusicItemCollection<Genre>? { return values.related("genres") }
    public var station: Station? { return values.single("station") }
    public var composers: MusicItemCollection<Artist>? { return values.related("composers") }
    public var musicVideos: MusicItemCollection<MusicVideo>? { return values.related("musicVideos") }
}

extension Song: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<Song, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<Song, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<Song, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try values.decodedRelated(property.name) }
    }
}

extension PartialMusicProperty where Root == Song {
    @_alwaysEmitIntoClient public static var artistURL: MusicExtendedAttributeProperty<Song, URL> {
        return MusicExtendedAttributeProperty("artistUrl")
    }
    public static var albums: MusicRelationshipProperty<Song, Album> {
        return MusicRelationshipProperty<Song, Album>("albums")
    }
    public static var artists: MusicRelationshipProperty<Song, Artist> {
        return MusicRelationshipProperty<Song, Artist>("artists")
    }
    public static var genres: MusicRelationshipProperty<Song, Genre> {
        return MusicRelationshipProperty<Song, Genre>("genres")
    }
    public static var station: MusicRelationshipProperty<Song, Station> {
        return MusicRelationshipProperty<Song, Station>("station")
    }
    public static var composers: MusicRelationshipProperty<Song, Artist> {
        return MusicRelationshipProperty<Song, Artist>("composers")
    }
    public static var musicVideos: MusicRelationshipProperty<Song, MusicVideo> {
        return MusicRelationshipProperty<Song, MusicVideo>("musicVideos")
    }
    public static var audioVariants: MusicExtendedAttributeProperty<Song, [AudioVariant]> {
        return MusicExtendedAttributeProperty<Song, [AudioVariant]>("audioVariants")
    }
}

extension Song: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        (id, self.values) = (MusicItemID(values.id), values)
    }

    // A written song also says which song of which catalog it is.
    public func encode(to encoder: any Encoder) throws {
        try values.encode(to: encoder)
        guard values.type == "songs" else { return }
        var written = encoder.container(keyedBy: SongMetaKeys.self)
        try written.encode(["musicKit_identifierSet": CatalogIdentifiers(song: values.id)], forKey: .meta)
    }
}

private enum SongMetaKeys: String, CodingKey {
    case meta
}

private struct CatalogIdentifiers: Encodable {
    struct Catalog: Encodable {
        let kind = "adamID"
        let value: String
    }

    let catalogID: Catalog
    let dataSources = ["catalog"]
    let id: String
    let isLibrary = false
    let type = "Song"

    init(song: String) {
        (catalogID, id) = (Catalog(value: song), song)
    }
}

extension Song: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "Song(id: " + id.rawValue.debugDescription + ", title: " + title.debugDescription
            + ", artistName: " + artistName.debugDescription + ")"
    }
    public var debugDescription: String { return description }
}

extension Song: PlayableMusicItem {}
extension Song: MusicCatalogChartRequestable {}
extension Song: MusicCatalogSearchable {}
extension Song: FilterableMusicItem {
    public typealias FilterType = SongFilter
}
extension Song: MusicLibraryAddable {}
extension Song: MusicPlaylistAddable {}
extension Song: MusicLibraryRequestable {
    public typealias LibraryFilter = LibrarySongFilter
    public typealias LibrarySortProperties = LibrarySongSortProperties
}
extension Song: MusicLibrarySearchable {}
extension Song: MusicRecentlyPlayedRequestable {}

public struct Station: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    public let id: MusicItemID
    let values: ItemValues

    public var artwork: Artwork? { return values.attribute("artwork") }
    public var contentRating: ContentRating? { return values.attribute("contentRating") }
    public var duration: TimeInterval? { return values.seconds }
    public var editorialNotes: EditorialNotes? { return values.attribute("editorialNotes") }
    public var episodeNumber: Int? { return values.attribute("episodeNumber") }
    public var isLive: Bool { return values.attribute("isLive") ?? false }
    public var name: String { return values.attribute("name") ?? "" }
    public var playParameters: PlayParameters? { return values.attribute("playParams") }
    public var stationProviderName: String? { return values.attribute("stationProviderName") }
    public var url: URL? { return values.attribute("url") }
}

extension Station: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<Station, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<Station, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<Station, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try values.decodedRelated(property.name) }
    }
}

extension Station: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        (id, self.values) = (MusicItemID(values.id), values)
    }

    public func encode(to encoder: any Encoder) throws { try values.encode(to: encoder) }
}

extension Station: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "Station(id: " + id.rawValue.debugDescription + ", name: " + name.debugDescription + ")"
    }
    public var debugDescription: String { return description }
}

extension Station: PlayableMusicItem {}
extension Station: MusicCatalogSearchable {}
extension Station: FilterableMusicItem {
    public typealias FilterType = StationFilter
}
extension Station: MusicPersonalRecommendationItem {}
extension Station: MusicRecentlyPlayedRequestable {}
