// MusicKit's MusicVideo items.
//
// Used by programs that import MusicKit. Uses the decoded values of `item_values.swift`.
// Made from Apple's declared names by the writer's script.
//
// Main parts, in order: MusicVideo.

import Foundation

public struct MusicVideo: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    public let id: MusicItemID
    let values: ItemValues

    public var artwork: Artwork? { return values.attribute("artwork") }
    public var albumTitle: String? { return values.attribute("albumName") }
    public var artistName: String { return values.attribute("artistName") ?? "" }
    public var artistURL: URL? { return values.attribute("artistUrl") }
    public var contentRating: ContentRating? { return values.attribute("contentRating") }
    public var duration: TimeInterval? { return values.seconds }
    public var editorialNotes: EditorialNotes? { return values.attribute("editorialNotes") }
    public var endTime: TimeInterval? { return values.attribute("endTime") }
    public var genreNames: [String] { return values.attribute("genreNames") ?? [] }
    public var has4K: Bool? { return values.attribute("has4K") }
    public var hasHDR: Bool? { return values.attribute("hasHDR") }
    public var isPreview: Bool { return values.attribute("isPreview") ?? false }
    public var isrc: String? { return values.attribute("isrc") }
    public var lastPlayedDate: Date? { return values.attribute("lastPlayedDate") }
    public var libraryAddedDate: Date? { return values.attribute("dateAdded") }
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
    public var songs: MusicItemCollection<Song>? { return values.related("songs") }
    public var moreByArtist: MusicItemCollection<MusicVideo>? { return values.related("moreByArtist") }
    public var moreInGenre: MusicItemCollection<MusicVideo>? { return values.related("moreInGenre") }
}

extension MusicVideo: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<MusicVideo, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<MusicVideo, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<MusicVideo, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try values.decodedRelated(property.name) }
    }
}

extension PartialMusicProperty where Root == MusicVideo {
    @_alwaysEmitIntoClient public static var artistURL: MusicExtendedAttributeProperty<MusicVideo, URL> {
        return MusicExtendedAttributeProperty("artistUrl")
    }
    public static var albums: MusicRelationshipProperty<MusicVideo, Album> {
        return MusicRelationshipProperty<MusicVideo, Album>("albums")
    }
    public static var artists: MusicRelationshipProperty<MusicVideo, Artist> {
        return MusicRelationshipProperty<MusicVideo, Artist>("artists")
    }
    public static var genres: MusicRelationshipProperty<MusicVideo, Genre> {
        return MusicRelationshipProperty<MusicVideo, Genre>("genres")
    }
    public static var songs: MusicRelationshipProperty<MusicVideo, Song> {
        return MusicRelationshipProperty<MusicVideo, Song>("songs")
    }
    public static var moreByArtist: MusicRelationshipProperty<MusicVideo, MusicVideo> {
        return MusicRelationshipProperty<MusicVideo, MusicVideo>("moreByArtist")
    }
    public static var moreInGenre: MusicRelationshipProperty<MusicVideo, MusicVideo> {
        return MusicRelationshipProperty<MusicVideo, MusicVideo>("moreInGenre")
    }
}

extension MusicVideo: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        (id, self.values) = (MusicItemID(values.id), values)
    }

    public func encode(to encoder: any Encoder) throws { try values.encode(to: encoder) }
}

extension MusicVideo: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "MusicVideo(id: " + id.rawValue.debugDescription + ", title: " + title.debugDescription + ")"
    }
    public var debugDescription: String { return description }
}

extension MusicVideo: MusicCatalogChartRequestable {}
extension MusicVideo: MusicCatalogSearchable {}
extension MusicVideo: FilterableMusicItem {
    public typealias FilterType = MusicVideoFilter
}
extension MusicVideo: MusicLibraryAddable {}
extension MusicVideo: MusicPlaylistAddable {}
extension MusicVideo: MusicLibraryRequestable {
    public typealias LibraryFilter = LibraryMusicVideoFilter
    public typealias LibrarySortProperties = LibraryMusicVideoSortProperties
}
extension MusicVideo: MusicLibrarySearchable {}
extension MusicVideo: MusicRecentlyPlayedRequestable {}
