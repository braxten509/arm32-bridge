// MusicKit's Curator and RadioShow and RecordLabel items.
//
// Used by programs that import MusicKit. Uses the decoded values of `item_values.swift`.
// Made from Apple's declared names by the writer's script.
//
// Main parts, in order: Curator, then RadioShow, then RecordLabel.

import Foundation

public struct Curator: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    public let id: MusicItemID
    let values: ItemValues

    public var artwork: Artwork? { return values.attribute("artwork") }
    public var editorialNotes: EditorialNotes? { return values.attribute("editorialNotes") }
    public var kind: Curator.Kind { return values.attribute("kind") ?? .editorial }
    public var name: String { return values.attribute("name") ?? "" }
    public var url: URL? { return values.attribute("url") }
    public var playlists: MusicItemCollection<Playlist>? { return values.related("playlists") }
}

extension Curator: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<Curator, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<Curator, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<Curator, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try values.decodedRelated(property.name) }
    }
}

extension PartialMusicProperty where Root == Curator {
    public static var playlists: MusicRelationshipProperty<Curator, Playlist> {
        return MusicRelationshipProperty<Curator, Playlist>("playlists")
    }
}

extension Curator: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        (id, self.values) = (MusicItemID(values.id), values)
    }

    public func encode(to encoder: any Encoder) throws { try values.encode(to: encoder) }
}

extension Curator: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "Curator(id: " + id.rawValue.debugDescription + ", name: " + name.debugDescription + ")"
    }
    public var debugDescription: String { return description }
}

extension Curator: MusicCatalogSearchable {}
extension Curator: FilterableMusicItem {
    public typealias FilterType = CuratorFilter
}

public struct RadioShow: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    public let id: MusicItemID
    let values: ItemValues

    public var artwork: Artwork? { return values.attribute("artwork") }
    public var editorialNotes: EditorialNotes? { return values.attribute("editorialNotes") }
    public var hostName: String? { return values.attribute("hostName") }
    public var name: String { return values.attribute("name") ?? "" }
    public var url: URL? { return values.attribute("url") }
    public var playlists: MusicItemCollection<Playlist>? { return values.related("playlists") }
}

extension RadioShow: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<RadioShow, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<RadioShow, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<RadioShow, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try values.decodedRelated(property.name) }
    }
}

extension PartialMusicProperty where Root == RadioShow {
    public static var playlists: MusicRelationshipProperty<RadioShow, Playlist> {
        return MusicRelationshipProperty<RadioShow, Playlist>("playlists")
    }
}

extension RadioShow: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        (id, self.values) = (MusicItemID(values.id), values)
    }

    public func encode(to encoder: any Encoder) throws { try values.encode(to: encoder) }
}

extension RadioShow: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "RadioShow(id: " + id.rawValue.debugDescription + ", name: " + name.debugDescription + ")"
    }
    public var debugDescription: String { return description }
}

extension RadioShow: MusicCatalogSearchable {}
extension RadioShow: FilterableMusicItem {
    public typealias FilterType = RadioShowFilter
}

public struct RecordLabel: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    public let id: MusicItemID
    let values: ItemValues

    public var artwork: Artwork? { return values.attribute("artwork") }
    public var shortDescription: String? { return values.description("short") }
    public var standardDescription: String? { return values.description("standard") }
    public var name: String { return values.attribute("name") ?? "" }
    public var url: URL? { return values.attribute("url") }
    public var latestReleases: MusicItemCollection<Album>? { return values.related("latestReleases") }
    public var topReleases: MusicItemCollection<Album>? { return values.related("topReleases") }
}

extension RecordLabel: MusicPropertyContainer {
    @usableFromInline internal subscript<Value>(
        property property: MusicAttributeProperty<RecordLabel, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<Value>(
        property property: MusicExtendedAttributeProperty<RecordLabel, Value>
    ) -> Value?
    where Value: Decodable {
        get throws { return try values.decoded(property.name) }
    }
    @usableFromInline internal subscript<RelatedMusicItemType>(
        property property: MusicRelationshipProperty<RecordLabel, RelatedMusicItemType>
    ) -> MusicItemCollection<RelatedMusicItemType>?
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable {
        get throws { return try values.decodedRelated(property.name) }
    }
}

extension PartialMusicProperty where Root == RecordLabel {
    @_alwaysEmitIntoClient public static var latestReleases: MusicRelationshipProperty<RecordLabel, Album> {
        return MusicRelationshipProperty("latest-releases", kind: .association)
    }
    @_alwaysEmitIntoClient public static var topReleases: MusicRelationshipProperty<RecordLabel, Album> {
        return MusicRelationshipProperty("top-releases", kind: .association)
    }
}

extension RecordLabel: Codable {
    public init(from decoder: any Decoder) throws {
        let values = try ItemValues(from: decoder)
        (id, self.values) = (MusicItemID(values.id), values)
    }

    public func encode(to encoder: any Encoder) throws { try values.encode(to: encoder) }
}

extension RecordLabel: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "RecordLabel(id: " + id.rawValue.debugDescription + ", name: " + name.debugDescription + ")"
    }
    public var debugDescription: String { return description }
}

extension RecordLabel: MusicCatalogSearchable {}
extension RecordLabel: FilterableMusicItem {
    public typealias FilterType = RecordLabelFilter
}
