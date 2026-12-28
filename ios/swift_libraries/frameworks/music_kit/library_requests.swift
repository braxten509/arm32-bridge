// Asking the player's library, which may not be read.
//
// Used by programs that list the player's own songs and playlists.
// Uses `MusicLibrary.Error`.
//
// Main parts, in order: filter values, the plain request, sections, and search.

import Foundation

public protocol MusicLibraryRequestFilterValueEquatable {}
extension Bool: MusicLibraryRequestFilterValueEquatable {}
extension MusicItemID: MusicLibraryRequestFilterValueEquatable {}
extension String: MusicLibraryRequestFilterValueEquatable {}

public protocol MusicLibraryRequestFilterValueMembershipComparable {}
extension MusicItemID: MusicLibraryRequestFilterValueMembershipComparable {}

// Narrowing and ordering change which items would come back; none do, so nothing of it is kept.
public struct MusicLibraryRequest<MusicItemType> where MusicItemType: MusicLibraryRequestable {
    public init() {}

    public var limit: Int = 0
    public var offset: Int = 0
    public var includeOnlyDownloadedContent: Bool = false

    public mutating func filter<RelatedMusicItemType>(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, MusicItemCollection<RelatedMusicItemType>?>,
        contains relatedItem: RelatedMusicItemType
    ) where RelatedMusicItemType: MusicItem {}

    public mutating func filter(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, String>, contains text: String
    ) {}

    public mutating func filter(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, String?>, contains text: String
    ) {}

    public mutating func filter<Value>(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, Value>, equalTo value: Value
    ) where Value: MusicLibraryRequestFilterValueEquatable {}

    public mutating func filter<Value>(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, Value?>, equalTo value: Value?
    ) where Value: MusicLibraryRequestFilterValueEquatable {}

    public mutating func filter<Value>(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, Value>, memberOf values: [Value]
    ) where Value: MusicLibraryRequestFilterValueMembershipComparable {}

    public mutating func filter<Value>(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, Value?>, memberOf values: [Value?]
    ) where Value: MusicLibraryRequestFilterValueMembershipComparable {}

    public mutating func filter(text: String) {}

    public mutating func sort<Value>(
        by keyPath: KeyPath<MusicItemType.LibrarySortProperties, Value>, ascending: Bool
    ) {}

    public func response() async throws -> MusicLibraryResponse<MusicItemType> {
        throw MusicLibrary.Error.permissionDenied
    }
}

public struct MusicLibraryResponse<MusicItemType> where MusicItemType: MusicItem {
    public let items: MusicItemCollection<MusicItemType>
}

extension MusicLibraryResponse: Equatable where MusicItemType: Equatable {}
extension MusicLibraryResponse: Hashable where MusicItemType: Hashable {}
extension MusicLibraryResponse: Sendable {}

extension MusicLibraryResponse: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return "MusicLibraryResponse(\(items))" }
    public var debugDescription: String { return description }
}

// MARK: Sections

public struct TitledSection: Equatable, Hashable, Identifiable, Sendable {
    public let title: String
    public var id: MusicItemID { return MusicItemID(title) }
}

extension TitledSection: MusicLibrarySectionRequestable {}

@dynamicMemberLookup
public struct MusicLibrarySection<SectionType, MusicItemType>
where SectionType: MusicLibrarySectionRequestable, MusicItemType: MusicLibraryRequestable {
    let section: SectionType
    public let items: MusicItemCollection<MusicItemType>

    public subscript<T>(dynamicMember keyPath: KeyPath<SectionType, T>) -> T {
        return section[keyPath: keyPath]
    }
}

extension MusicLibrarySection: Identifiable {
    public var id: MusicItemID {
        if let item = section as? any MusicItem { return item.id }
        if let titled = section as? TitledSection { return titled.id }
        return MusicItemID("")
    }
}

extension MusicLibrarySection: Equatable where SectionType: Equatable, MusicItemType: Equatable {
    public static func == (
        a: MusicLibrarySection<SectionType, MusicItemType>, b: MusicLibrarySection<SectionType, MusicItemType>
    ) -> Bool {
        return a.section == b.section && a.items == b.items
    }
}

extension MusicLibrarySection: Hashable where SectionType: Hashable, MusicItemType: Hashable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(section)
        hasher.combine(items)
    }
}

extension MusicLibrarySection: Sendable where SectionType: Sendable {}

extension MusicLibrarySection: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return "MusicLibrarySection(\(section), \(items))" }
    public var debugDescription: String { return description }
}

public struct MusicLibrarySectionedRequest<SectionType, MusicItemType>
where SectionType: MusicLibrarySectionRequestable, MusicItemType: MusicLibraryRequestable {
    public init() {}

    public var limit: Int = 0
    public var offset: Int = 0
    public var includeOnlyDownloadedContent: Bool = false

    public mutating func filterItems<RelatedMusicItemType>(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, MusicItemCollection<RelatedMusicItemType>?>,
        contains relatedItem: RelatedMusicItemType
    ) where RelatedMusicItemType: MusicItem {}

    public mutating func filterItems(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, String>, contains text: String
    ) {}

    public mutating func filterItems(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, String?>, contains text: String
    ) {}

    public mutating func filterItems<Value>(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, Value>, equalTo value: Value
    ) where Value: MusicLibraryRequestFilterValueEquatable {}

    public mutating func filterItems<Value>(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, Value?>, equalTo value: Value?
    ) where Value: MusicLibraryRequestFilterValueEquatable {}

    public mutating func filterItems<Value>(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, Value>, memberOf values: [Value]
    ) where Value: MusicLibraryRequestFilterValueMembershipComparable {}

    public mutating func filterItems<Value>(
        matching keyPath: KeyPath<MusicItemType.LibraryFilter, Value?>, memberOf values: [Value?]
    ) where Value: MusicLibraryRequestFilterValueMembershipComparable {}

    public mutating func filterItems(text: String) {}

    public mutating func sortItems<Value>(
        by keyPath: KeyPath<MusicItemType.LibrarySortProperties, Value>, ascending: Bool
    ) {}

    public mutating func filterSections(
        matching keyPath: KeyPath<SectionType.LibraryFilter, String>, contains text: String
    ) where SectionType: MusicLibraryRequestable {}

    public mutating func filterSections(
        matching keyPath: KeyPath<SectionType.LibraryFilter, String?>, contains text: String
    ) where SectionType: MusicLibraryRequestable {}

    public mutating func filterSections<Value>(
        matching keyPath: KeyPath<SectionType.LibraryFilter, Value>, equalTo value: Value
    ) where SectionType: MusicLibraryRequestable, Value: MusicLibraryRequestFilterValueEquatable {}

    public mutating func filterSections<Value>(
        matching keyPath: KeyPath<SectionType.LibraryFilter, Value?>, equalTo value: Value?
    ) where SectionType: MusicLibraryRequestable, Value: MusicLibraryRequestFilterValueEquatable {}

    public mutating func filterSections<Value>(
        matching keyPath: KeyPath<SectionType.LibraryFilter, Value>, memberOf values: [Value]
    ) where SectionType: MusicLibraryRequestable, Value: MusicLibraryRequestFilterValueMembershipComparable {}

    public mutating func filterSections<Value>(
        matching keyPath: KeyPath<SectionType.LibraryFilter, Value?>, memberOf values: [Value?]
    ) where SectionType: MusicLibraryRequestable, Value: MusicLibraryRequestFilterValueMembershipComparable {}

    public mutating func filterSections(text: String) where SectionType: MusicLibraryRequestable {}

    public mutating func sortSections<Value>(
        by keyPath: KeyPath<SectionType.LibrarySortProperties, Value>, ascending: Bool
    ) where SectionType: MusicLibraryRequestable {}

    public func response() async throws -> MusicLibrarySectionedResponse<SectionType, MusicItemType> {
        throw MusicLibrary.Error.permissionDenied
    }
}

public struct MusicLibrarySectionedResponse<SectionType, MusicItemType>
where SectionType: MusicLibrarySectionRequestable, MusicItemType: MusicLibraryRequestable {
    public let sections: [MusicLibrarySection<SectionType, MusicItemType>]
}

extension MusicLibrarySectionedResponse: Equatable where SectionType: Equatable, MusicItemType: Equatable {}
extension MusicLibrarySectionedResponse: Hashable where SectionType: Hashable, MusicItemType: Hashable {}
extension MusicLibrarySectionedResponse: Sendable where SectionType: Sendable {}

extension MusicLibrarySectionedResponse: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return "MusicLibrarySectionedResponse(\(sections))" }
    public var debugDescription: String { return description }
}

// MARK: Search

public struct MusicLibrarySearchRequest: Equatable, Hashable, Sendable {
    public init(term: String, types: [any MusicLibrarySearchable.Type]) {
        self.term = term
        wanted = types.map { String(describing: $0) }
        kept = Kinds(types: types)
    }

    /// The kinds asked for, compared by their names.
    private struct Kinds: @unchecked Sendable {
        let types: [any MusicLibrarySearchable.Type]
    }

    private let wanted: [String]
    private let kept: Kinds

    public let term: String
    public var types: [any MusicLibrarySearchable.Type] { return kept.types }
    public var includeTopResults: Bool = false
    public var limit: Int = 25

    public func response() async throws -> MusicLibrarySearchResponse {
        throw MusicLibrary.Error.permissionDenied
    }

    public static func == (a: MusicLibrarySearchRequest, b: MusicLibrarySearchRequest) -> Bool {
        return a.term == b.term && a.wanted == b.wanted && a.includeTopResults == b.includeTopResults
            && a.limit == b.limit
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(term)
        hasher.combine(wanted)
    }
}

public struct MusicLibrarySearchResponse: Equatable, Hashable, Sendable {
    public let albums: MusicItemCollection<Album>
    public let artists: MusicItemCollection<Artist>
    public let musicVideos: MusicItemCollection<MusicVideo>
    public let playlists: MusicItemCollection<Playlist>
    public let songs: MusicItemCollection<Song>
    public let topResults: MusicItemCollection<MusicLibrarySearchResponse.TopResult>
}

extension MusicLibrarySearchResponse: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "MusicLibrarySearchResponse(\(albums.count) albums, \(artists.count) artists, \(songs.count) songs)"
    }
    public var debugDescription: String { return description }
}
