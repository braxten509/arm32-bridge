// MusicKit's Playlist and Playlist.Entry items.
//
// Used by programs that import MusicKit. Uses the decoded values of `item_values.swift`.
// Made from Apple's declared names by the writer's script.
//
// Main parts, in order: Playlist, then Playlist.Entry.

import Foundation

public struct Playlist: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    public let id: MusicItemID
    let values: ItemValues

    public var artwork: Artwork? { return values.attribute("artwork") }
    public var curatorName: String? { return values.attribute("curatorName") }
    public var isChart: Bool? { return values.attribute("isChart") }
    public var kind: Playlist.Kind? { return values.attribute("kind") }
    public var lastModifiedDate: Date? { return values.attribute("lastModifiedDate") }
    public var lastPlayedDate: Date? { return values.attribute("lastPlayedDate") }
    public var libraryAddedDate: Date? { return values.attribute("dateAdded") }
    public var name: String { return values.attribute("name") ?? "" }
    public var playParameters: PlayParameters? { return values.attribute("playParams") }
    public var shortDescription: String? { return values.description("short") }
    public var standardDescription: String? { return values.description("standard") }
    public var url: URL? { return values.attribute("url") }
    public var curator: Curator? { return values.single("curator") }
    public var entries: MusicItemCollection<Playlist.Entry>? { return values.related("entries") }
    public var radioShow: RadioShow? { return values.single("radioShow") }
    public var tracks: MusicItemCollection<Track>? { return values.related("tracks") }
    public var featuredArtists: MusicItemCollection<Artist>? { return values.related("featuredArtists") }
    public var moreByCurator: MusicItemCollection<Playlist>? { return values.related("moreByCurator") }
}

extension Playlist: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<Playlist, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<Playlist, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<Playlist, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try values.decodedRelated(property.name) }
    }
}

extension PartialMusicProperty where Root == Playlist {
    public static var tracks: MusicRelationshipProperty<Playlist, Track> {
        return MusicRelationshipProperty<Playlist, Track>("tracks")
    }
    public static var featuredArtists: MusicRelationshipProperty<Playlist, Artist> {
        return MusicRelationshipProperty<Playlist, Artist>("featuredArtists")
    }
    public static var moreByCurator: MusicRelationshipProperty<Playlist, Playlist> {
        return MusicRelationshipProperty<Playlist, Playlist>("moreByCurator")
    }
    public static var curator: MusicRelationshipProperty<Playlist, Curator> {
        return MusicRelationshipProperty<Playlist, Curator>("curator")
    }
    public static var entries: MusicRelationshipProperty<Playlist, Playlist.Entry> {
        return MusicRelationshipProperty<Playlist, Playlist.Entry>("entries")
    }
    public static var radioShow: MusicRelationshipProperty<Playlist, RadioShow> {
        return MusicRelationshipProperty<Playlist, RadioShow>("radioShow")
    }
}

extension Playlist: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        (id, self.values) = (MusicItemID(values.id), values)
    }

    public func encode(to encoder: any Encoder) throws { try values.encode(to: encoder) }
}

extension Playlist: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "Playlist(id: " + id.rawValue.debugDescription + ", name: " + name.debugDescription + ")"
    }
    public var debugDescription: String { return description }
}

extension Playlist: PlayableMusicItem {}
extension Playlist: MusicCatalogChartRequestable {}
extension Playlist: MusicCatalogSearchable {}
extension Playlist: FilterableMusicItem {
    public typealias FilterType = PlaylistFilter
}
extension Playlist: MusicLibraryAddable {}
extension Playlist: MusicPlaylistAddable {}
extension Playlist: MusicLibraryRequestable {
    public typealias LibraryFilter = LibraryPlaylistFilter
    public typealias LibrarySortProperties = LibraryPlaylistSortProperties
}
extension Playlist: MusicLibrarySectionRequestable {}
extension Playlist: MusicLibrarySearchable {}
extension Playlist: MusicPersonalRecommendationItem {}

extension Playlist {
    public struct Entry: MusicItem, Equatable, Hashable, Identifiable, Sendable {
        public let id: MusicItemID
        let values: ItemValues

        public var artwork: Artwork? { return values.attribute("artwork") }
        public var albumTitle: String? { return values.attribute("albumName") }
        public var artistName: String { return values.attribute("artistName") ?? "" }
        public var artistURL: URL? { return values.attribute("artistUrl") }
        public var contentRating: ContentRating? { return values.attribute("contentRating") }
        public var duration: TimeInterval? { return values.seconds }
        public var editorialNotes: EditorialNotes? { return values.attribute("editorialNotes") }
        public var genreNames: [String] { return values.attribute("genreNames") ?? [] }
        public var lastPlayedDate: Date? { return values.attribute("lastPlayedDate") }
        public var libraryAddedDate: Date? { return values.attribute("dateAdded") }
        public var playCount: Int? { return values.attribute("playCount") }
        public var isrc: String? { return values.attribute("isrc") }
        public var item: Playlist.Entry.Item? { return values.single("item") }
        public var playParameters: PlayParameters? { return values.attribute("playParams") }
        public var position: Int { return values.attribute("position") ?? 0 }
        public var previewAssets: [PreviewAsset]? { return values.attribute("previews") }
        public var releaseDate: Date? { return values.attribute("releaseDate") }
        public var title: String { return values.attribute("title") ?? "" }
        public var url: URL? { return values.attribute("url") }
    }
}

extension Playlist.Entry: MusicPropertyContainer {}

extension Playlist.Entry: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        (id, self.values) = (MusicItemID(values.id), values)
    }

    public func encode(to encoder: any Encoder) throws { try values.encode(to: encoder) }
}

extension Playlist.Entry: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "Entry(id: " + id.rawValue.debugDescription + ", title: " + title.debugDescription + ")"
    }
    public var debugDescription: String { return description }
}

extension Playlist.Entry: PlayableMusicItem {}
extension Playlist.Entry: MusicLibraryAddable {}
extension Playlist.Entry: MusicPlaylistAddable {}
extension Playlist.Entry: MusicLibraryRequestable {
    public typealias LibraryFilter = LibraryPlaylistEntryFilter
    public typealias LibrarySortProperties = LibraryPlaylistEntrySortProperties
}
