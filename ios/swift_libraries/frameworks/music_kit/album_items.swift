// MusicKit's Album items.
//
// Used by programs that import MusicKit. Uses the decoded values of `item_values.swift`.
// Made from Apple's declared names by the writer's script.
//
// Main parts, in order: Album.

import Foundation

public struct Album: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    public let id: MusicItemID
    let values: ItemValues

    public var artwork: Artwork? { return values.attribute("artwork") }
    public var artistName: String { return values.attribute("artistName") ?? "" }
    public var artistURL: URL? { return values.attribute("artistUrl") }
    public var audioVariants: [AudioVariant]? { return values.attribute("audioVariants") }
    public var contentRating: ContentRating? { return values.attribute("contentRating") }
    public var copyright: String? { return values.attribute("copyright") }
    public var editorialNotes: EditorialNotes? { return values.attribute("editorialNotes") }
    public var genreNames: [String] { return values.attribute("genreNames") ?? [] }
    public var isAppleDigitalMaster: Bool? { return values.attribute("isMasteredForItunes") }
    public var isCompilation: Bool? { return values.attribute("isCompilation") }
    public var isComplete: Bool? { return values.attribute("isComplete") }
    public var isSingle: Bool? { return values.attribute("isSingle") }
    public var lastPlayedDate: Date? { return values.attribute("lastPlayedDate") }
    public var libraryAddedDate: Date? { return values.attribute("dateAdded") }
    public var playParameters: PlayParameters? { return values.attribute("playParams") }
    public var recordLabelName: String? { return values.attribute("recordLabelName") }
    public var releaseDate: Date? { return values.attribute("releaseDate") }
    public var title: String { return values.attribute("name") ?? "" }
    public var trackCount: Int { return values.attribute("trackCount") ?? 0 }
    public var upc: String? { return values.attribute("upc") }
    public var url: URL? { return values.attribute("url") }
    public var artists: MusicItemCollection<Artist>? { return values.related("artists") }
    public var genres: MusicItemCollection<Genre>? { return values.related("genres") }
    public var tracks: MusicItemCollection<Track>? { return values.related("tracks") }
    public var recordLabels: MusicItemCollection<RecordLabel>? { return values.related("recordLabels") }
    public var appearsOn: MusicItemCollection<Playlist>? { return values.related("appearsOn") }
    public var otherVersions: MusicItemCollection<Album>? { return values.related("otherVersions") }
    public var relatedAlbums: MusicItemCollection<Album>? { return values.related("relatedAlbums") }
    public var relatedVideos: MusicItemCollection<MusicVideo>? { return values.related("relatedVideos") }
}

extension Album: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<Album, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<Album, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<Album, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try values.decodedRelated(property.name) }
    }
}

extension PartialMusicProperty where Root == Album {
    @_alwaysEmitIntoClient public static var artistURL: MusicExtendedAttributeProperty<Album, URL> {
        return MusicExtendedAttributeProperty("artistUrl")
    }
    public static var artists: MusicRelationshipProperty<Album, Artist> {
        return MusicRelationshipProperty<Album, Artist>("artists")
    }
    public static var genres: MusicRelationshipProperty<Album, Genre> {
        return MusicRelationshipProperty<Album, Genre>("genres")
    }
    public static var tracks: MusicRelationshipProperty<Album, Track> {
        return MusicRelationshipProperty<Album, Track>("tracks")
    }
    public static var recordLabels: MusicRelationshipProperty<Album, RecordLabel> {
        return MusicRelationshipProperty<Album, RecordLabel>("recordLabels")
    }
    public static var appearsOn: MusicRelationshipProperty<Album, Playlist> {
        return MusicRelationshipProperty<Album, Playlist>("appearsOn")
    }
    public static var otherVersions: MusicRelationshipProperty<Album, Album> {
        return MusicRelationshipProperty<Album, Album>("otherVersions")
    }
    public static var relatedAlbums: MusicRelationshipProperty<Album, Album> {
        return MusicRelationshipProperty<Album, Album>("relatedAlbums")
    }
    public static var relatedVideos: MusicRelationshipProperty<Album, MusicVideo> {
        return MusicRelationshipProperty<Album, MusicVideo>("relatedVideos")
    }
    public static var audioVariants: MusicExtendedAttributeProperty<Album, [AudioVariant]> {
        return MusicExtendedAttributeProperty<Album, [AudioVariant]>("audioVariants")
    }
}

extension Album: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        (id, self.values) = (MusicItemID(values.id), values)
    }

    public func encode(to encoder: any Encoder) throws { try values.encode(to: encoder) }
}

extension Album: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "Album(id: " + id.rawValue.debugDescription + ", title: " + title.debugDescription + ")"
    }
    public var debugDescription: String { return description }
}

extension Album: PlayableMusicItem {}
extension Album: MusicCatalogChartRequestable {}
extension Album: MusicCatalogSearchable {}
extension Album: FilterableMusicItem {
    public typealias FilterType = AlbumFilter
}
extension Album: MusicLibraryAddable {}
extension Album: MusicPlaylistAddable {}
extension Album: MusicLibraryRequestable {
    public typealias LibraryFilter = LibraryAlbumFilter
    public typealias LibrarySortProperties = LibraryAlbumSortProperties
}
extension Album: MusicLibrarySectionRequestable {}
extension Album: MusicLibrarySearchable {}
extension Album: MusicPersonalRecommendationItem {}
