// Asking Apple Music's catalog. Each request keeps what was asked and answers that it may not.
//
// Used by programs that search or list the catalog.
// Uses `MusicTokenRequestError`; answers can still be decoded from JSON a program has.
//
// Main parts, in order: resources, search, suggestions, charts, recently played, recommendations.

import Foundation

public struct MusicCatalogResourceRequestOption: Equatable, Hashable, Sendable {
    private let number: Int

    public static let findEquivalents = MusicCatalogResourceRequestOption(number: 0)
}

extension MusicCatalogResourceRequestOption: CustomStringConvertible {
    public var description: String { return "findEquivalents" }
}

public struct MusicCatalogResourceRequest<MusicItemType>: Sendable
where MusicItemType: MusicItem, MusicItemType: Decodable {
    public init() where MusicItemType: MusicCatalogTopLevelResourceRequesting {}

    public init<Value>(
        matching keyPath: KeyPath<MusicItemType.FilterType, Value>, equalTo value: Value
    ) where MusicItemType: FilterableMusicItem {}

    public init<Value>(
        matching keyPath: KeyPath<MusicItemType.FilterType, Value>, memberOf values: [Value]
    ) where MusicItemType: FilterableMusicItem {}

    public var limit: Int? = nil
    public var properties: [PartialMusicAsyncProperty<MusicItemType>] = []
    public var options: [MusicCatalogResourceRequestOption] = []

    public func response() async throws -> MusicCatalogResourceResponse<MusicItemType> {
        throw MusicTokenRequestError.permissionDenied
    }
}

public struct MusicCatalogResourceResponse<MusicItemType> where MusicItemType: MusicItem {
    public let items: MusicItemCollection<MusicItemType>

    public func item(for id: MusicItemID) -> MusicItemType? { return items.first { $0.id == id } }
}

extension MusicCatalogResourceResponse: Equatable where MusicItemType: Equatable {}
extension MusicCatalogResourceResponse: Hashable where MusicItemType: Hashable {}
extension MusicCatalogResourceResponse: Sendable {}
extension MusicCatalogResourceResponse: Decodable where MusicItemType: Decodable {}
extension MusicCatalogResourceResponse: Encodable where MusicItemType: Encodable {}

extension MusicCatalogResourceResponse: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return "MusicCatalogResourceResponse(\(items))" }
    public var debugDescription: String { return description }
}

// MARK: Search

public struct MusicCatalogSearchRequest {
    public init(term: String, types: [any MusicCatalogSearchable.Type]) {
        (self.term, asked) = (term, types)
    }

    private let asked: [any MusicCatalogSearchable.Type]

    public let term: String
    public var types: [any MusicCatalogSearchable.Type] { return asked }
    public var limit: Int? = nil
    public var offset: Int? = nil
    public var includeTopResults: Bool = false

    public func response() async throws -> MusicCatalogSearchResponse {
        throw MusicTokenRequestError.permissionDenied
    }
}

public struct MusicCatalogSearchResponse: Equatable, Hashable {
    public let albums: MusicItemCollection<Album>
    public let artists: MusicItemCollection<Artist>
    public let curators: MusicItemCollection<Curator>
    public let musicVideos: MusicItemCollection<MusicVideo>
    public let playlists: MusicItemCollection<Playlist>
    public let radioShows: MusicItemCollection<RadioShow>
    public let recordLabels: MusicItemCollection<RecordLabel>
    public let songs: MusicItemCollection<Song>
    public let stations: MusicItemCollection<Station>
    public let topResults: MusicItemCollection<MusicCatalogSearchResponse.TopResult>
}

extension MusicCatalogSearchResponse: Codable {}

extension MusicCatalogSearchResponse: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "MusicCatalogSearchResponse(\(albums.count) albums, \(artists.count) artists, \(songs.count) songs)"
    }
    public var debugDescription: String { return description }
}

// Printed as what a program sets; the kinds asked for are not listed.
extension MusicCatalogSearchRequest: CustomReflectable {
    public var customMirror: Mirror {
        return Mirror(
            self,
            children: [
                "term": term, "limit": limit as Any, "offset": offset as Any,
                "includeTopResults": includeTopResults,
            ],
            displayStyle: .struct)
    }
}

public struct MusicCatalogSearchSuggestionsRequest {
    public init(term: String, includingTopResultsOfTypes types: [any MusicCatalogSearchable.Type] = []) {
        (self.term, asked) = (term, types)
    }

    private let asked: [any MusicCatalogSearchable.Type]

    public let term: String
    public var typesForTopResults: [any MusicCatalogSearchable.Type] { return asked }
    public var limit: Int? = nil

    public func response() async throws -> MusicCatalogSearchSuggestionsResponse {
        throw MusicTokenRequestError.permissionDenied
    }
}

public struct MusicCatalogSearchSuggestionsResponse: Equatable, Hashable, Sendable {
    public typealias TopResult = MusicCatalogSearchResponse.TopResult
    public let suggestions: [MusicCatalogSearchSuggestionsResponse.Suggestion]
    public let topResults: MusicItemCollection<MusicCatalogSearchSuggestionsResponse.TopResult>
}

extension MusicCatalogSearchSuggestionsResponse: Codable {}

extension MusicCatalogSearchSuggestionsResponse: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return "MusicCatalogSearchSuggestionsResponse(\(suggestions))" }
    public var debugDescription: String { return description }
}

extension MusicCatalogSearchSuggestionsResponse {
    public struct Suggestion: Codable, Equatable, Hashable, Identifiable, Sendable {
        public var id: String { return searchTerm }
        public let displayTerm: String
        public let searchTerm: String
    }
}

extension MusicCatalogSearchSuggestionsResponse.Suggestion: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return displayTerm }
    public var debugDescription: String { return "Suggestion(\(displayTerm.debugDescription))" }
}

// MARK: Charts

public struct MusicCatalogChart<MusicItemType>: Identifiable where MusicItemType: MusicCatalogChartRequestable {
    public let id: String
    public let kind: MusicCatalogChartKind
    public let title: String
    public let items: MusicItemCollection<MusicItemType>
}

extension MusicCatalogChart: Equatable where MusicItemType: Equatable {}
extension MusicCatalogChart: Hashable where MusicItemType: Hashable {}
extension MusicCatalogChart: Sendable {}
extension MusicCatalogChart: Decodable where MusicItemType: Decodable {}
extension MusicCatalogChart: Encodable where MusicItemType: Encodable {}

extension MusicCatalogChart: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return "MusicCatalogChart(\(id), \(title))" }
    public var debugDescription: String { return description }
}

public enum MusicCatalogChartKind: CaseIterable, Equatable, Hashable, Sendable {
    case mostPlayed
    case cityTop
    case dailyGlobalTop

    public nonisolated static var allCases: [MusicCatalogChartKind] { return [.mostPlayed, .cityTop, .dailyGlobalTop] }

    private var written: String {
        switch self {
        case .mostPlayed: return "most-played"
        case .cityTop: return "city-top"
        case .dailyGlobalTop: return "daily-global-top"
        }
    }
}

extension MusicCatalogChartKind: Codable {
    public init(from decoder: any Decoder) throws {
        let written = try decoder.singleValueContainer().decode(String.self)
        self = MusicCatalogChartKind.allCases.first { $0.written == written } ?? .mostPlayed
    }

    public func encode(to encoder: any Encoder) throws {
        var single = encoder.singleValueContainer()
        try single.encode(written)
    }
}

extension MusicCatalogChartKind: CustomStringConvertible {
    public var description: String { return written }
}

public struct MusicCatalogChartsRequest: Equatable, Hashable, Sendable {
    public init(
        genre: Genre? = nil, kinds: [MusicCatalogChartKind] = [.mostPlayed],
        types: [any MusicCatalogChartRequestable.Type]
    ) {
        (chosenGenre, chosenKinds) = (genre, kinds)
        asked = Types(types: types)
    }

    private struct Types: @unchecked Sendable, Hashable {
        let types: [any MusicCatalogChartRequestable.Type]

        static func == (a: Types, b: Types) -> Bool {
            return a.types.map { ObjectIdentifier($0) } == b.types.map { ObjectIdentifier($0) }
        }

        func hash(into hasher: inout Hasher) {
            for type in types { hasher.combine(ObjectIdentifier(type)) }
        }
    }

    private let chosenGenre: Genre?
    private let chosenKinds: [MusicCatalogChartKind]
    private let asked: Types

    public var genre: Genre? { return chosenGenre }
    public var kinds: [MusicCatalogChartKind] { return chosenKinds }
    public var types: [any MusicCatalogChartRequestable.Type] { return asked.types }
    public var limit: Int? = nil
    public var offset: Int? = nil

    public func response() async throws -> MusicCatalogChartsResponse {
        throw MusicTokenRequestError.permissionDenied
    }
}

public struct MusicCatalogChartsResponse: Equatable, Hashable, Sendable {
    public let albumCharts: [MusicCatalogChart<Album>]
    public let musicVideoCharts: [MusicCatalogChart<MusicVideo>]
    public let playlistCharts: [MusicCatalogChart<Playlist>]
    public let songCharts: [MusicCatalogChart<Song>]
}

extension MusicCatalogChartsResponse: Codable {}

extension MusicCatalogChartsResponse: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "MusicCatalogChartsResponse(\(albumCharts.count + songCharts.count) charts)"
    }
    public var debugDescription: String { return description }
}

// MARK: Recently played and recommendations

public typealias MusicRecentlyPlayedContainerRequest = MusicRecentlyPlayedRequest<RecentlyPlayedMusicItem>
public typealias MusicRecentlyPlayedContainerResponse = MusicRecentlyPlayedResponse<RecentlyPlayedMusicItem>

public struct MusicRecentlyPlayedRequest<MusicItemType>
where MusicItemType: MusicRecentlyPlayedRequestable, MusicItemType: Decodable {
    public init() {}

    public var limit: Int? = nil
    public var offset: Int? = nil

    public func response() async throws -> MusicRecentlyPlayedResponse<MusicItemType> {
        throw MusicTokenRequestError.permissionDenied
    }
}

public struct MusicRecentlyPlayedResponse<MusicItemType> where MusicItemType: MusicRecentlyPlayedRequestable {
    public let items: MusicItemCollection<MusicItemType>
}

extension MusicRecentlyPlayedResponse: Equatable where MusicItemType: Equatable {}
extension MusicRecentlyPlayedResponse: Hashable where MusicItemType: Hashable {}
extension MusicRecentlyPlayedResponse: Sendable {}
extension MusicRecentlyPlayedResponse: Decodable where MusicItemType: Decodable {}
extension MusicRecentlyPlayedResponse: Encodable where MusicItemType: Encodable {}

extension MusicRecentlyPlayedResponse: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return "MusicRecentlyPlayedResponse(\(items))" }
    public var debugDescription: String { return description }
}

public struct MusicPersonalRecommendation: MusicItem, Equatable, Hashable, Identifiable, Sendable {
    public let id: MusicItemID
    public let title: String?
    public let reason: String?
    public let nextRefreshDate: Date?
    private let held: MusicItemCollection<MusicPersonalRecommendation.Item>?

    private enum CodingKeys: String, CodingKey {
        case id, title, reason, nextRefreshDate
        case held = "items"
    }

    public var items: MusicItemCollection<MusicPersonalRecommendation.Item> { return held ?? [] }

    public var albums: MusicItemCollection<Album> {
        return MusicItemCollection(
            items.compactMap { item in
                if case .album(let album) = item { return album }
                return nil
            })
    }

    public var playlists: MusicItemCollection<Playlist> {
        return MusicItemCollection(
            items.compactMap { item in
                if case .playlist(let playlist) = item { return playlist }
                return nil
            })
    }

    public var stations: MusicItemCollection<Station> {
        return MusicItemCollection(
            items.compactMap { item in
                if case .station(let station) = item { return station }
                return nil
            })
    }

    public var types: [any MusicPersonalRecommendationItem.Type] {
        var found: [any MusicPersonalRecommendationItem.Type] = []
        if !albums.isEmpty { found.append(Album.self) }
        if !playlists.isEmpty { found.append(Playlist.self) }
        if !stations.isEmpty { found.append(Station.self) }
        return found
    }
}

extension MusicPersonalRecommendation: Codable {}

extension MusicPersonalRecommendation: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return "MusicPersonalRecommendation(\(id), \(title ?? ""))" }
    public var debugDescription: String { return description }
}

public struct MusicPersonalRecommendationsRequest: Equatable, Hashable, Sendable {
    public init() {}

    public init<S>(refreshing recommendations: S) where S: Sequence, S.Element == MusicPersonalRecommendation {
        refreshed = recommendations.map(\.id)
    }

    private var refreshed: [MusicItemID] = []
    public var limit: Int? = nil
    public var offset: Int? = nil

    public func response() async throws -> MusicPersonalRecommendationsResponse {
        throw MusicTokenRequestError.permissionDenied
    }
}

public struct MusicPersonalRecommendationsResponse: Equatable, Hashable, Sendable {
    public let recommendations: MusicItemCollection<MusicPersonalRecommendation>
}

extension MusicPersonalRecommendationsResponse: Codable {}

extension MusicPersonalRecommendationsResponse: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return "MusicPersonalRecommendationsResponse(\(recommendations))" }
    public var debugDescription: String { return description }
}
