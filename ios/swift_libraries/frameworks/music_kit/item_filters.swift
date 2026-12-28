// What a MusicKit request may be narrowed or ordered by.
//
// Used by programs that import MusicKit. Uses the decoded values of `item_values.swift`.
// Made from Apple's declared names by the writer's script.
//
// Main parts, in order: the filter and sort protocols.

import Foundation

public protocol AlbumFilter {
  var id: MusicItemID { get }
  var upc: String? { get }
}

public protocol LibraryAlbumFilter {
  var id: MusicItemID { get }
  var isCompilation: Bool? { get }
  var artists: MusicItemCollection<Artist>? { get }
  var genres: MusicItemCollection<Genre>? { get }
  var title: String { get }
  var artistName: String { get }
}

public protocol LibraryAlbumSortProperties {
  var artistName: String { get }
  var releaseDate: Date? { get }
  var title: String { get }
  var trackCount: Int { get }
  var lastPlayedDate: Date? { get }
  var libraryAddedDate: Date? { get }
}

public protocol ArtistFilter {
  var id: MusicItemID { get }
}

public protocol LibraryArtistFilter {
  var id: MusicItemID { get }
  var genres: MusicItemCollection<Genre>? { get }
  var playlists: MusicItemCollection<Playlist>? { get }
  var name: String { get }
}

public protocol LibraryArtistSortProperties {
  var albumCount: Int? { get }
  var libraryAddedDate: Date? { get }
  var name: String { get }
}

public protocol CuratorFilter {
  var id: MusicItemID { get }
}

public protocol GenreFilter {
  var id: MusicItemID { get }
}

public protocol LibraryGenreFilter {
  var id: MusicItemID { get }
  var name: String { get }
}

public protocol LibraryGenreSortProperties {
  var libraryAddedDate: Date? { get }
  var name: String { get }
}

public protocol MusicVideoFilter {
  var id: MusicItemID { get }
  var isrc: String? { get }
}

public protocol LibraryMusicVideoFilter {
  var id: MusicItemID { get }
  var albums: MusicItemCollection<Album>? { get }
  var artists: MusicItemCollection<Artist>? { get }
  var genres: MusicItemCollection<Genre>? { get }
  var albumTitle: String? { get }
  var artistName: String? { get }
  var title: String { get }
}

public protocol LibraryMusicVideoSortProperties {
  var albumTitle: String? { get }
  var artistName: String? { get }
  var duration: TimeInterval? { get }
  var lastPlayedDate: Date? { get }
  var libraryAddedDate: Date? { get }
  var playCount: Int? { get }
  var title: String { get }
  var trackNumber: Int? { get }
}

public protocol PlaylistFilter {
  var id: MusicItemID { get }
}

public protocol LibraryPlaylistFilter {
  var id: MusicItemID { get }
  var name: String { get }
}

public protocol LibraryPlaylistSortProperties {
  var lastPlayedDate: Date? { get }
  var libraryAddedDate: Date? { get }
  var name: String { get }
}

public protocol LibraryPlaylistEntryFilter {
  var id: MusicItemID { get }
}

public protocol LibraryPlaylistEntrySortProperties {
}

public protocol RadioShowFilter {
  var id: MusicItemID { get }
}

public protocol RecordLabelFilter {
  var id: MusicItemID { get }
}

public protocol SongFilter {
  var id: MusicItemID { get }
  var isrc: String? { get }
}

public protocol LibrarySongFilter {
  var id: MusicItemID { get }
  var albums: MusicItemCollection<Album>? { get }
  var artists: MusicItemCollection<Artist>? { get }
  var genres: MusicItemCollection<Genre>? { get }
  var albumTitle: String? { get }
  var artistName: String? { get }
  var composerName: String? { get }
  var title: String { get }
}

public protocol LibrarySongSortProperties {
  var albumTitle: String? { get }
  var artistName: String? { get }
  var composerName: String? { get }
  var discNumber: Int? { get }
  var duration: TimeInterval? { get }
  var lastPlayedDate: Date? { get }
  var libraryAddedDate: Date? { get }
  var playCount: Int? { get }
  var title: String { get }
  var trackNumber: Int? { get }
}

public protocol StationFilter {
  var id: MusicItemID { get }
}

public protocol LibraryTrackFilter {
  var id: MusicItemID { get }
  var albums: MusicItemCollection<Album>? { get }
  var artists: MusicItemCollection<Artist>? { get }
  var genres: MusicItemCollection<Genre>? { get }
  var albumTitle: String? { get }
  var artistName: String? { get }
  var title: String { get }
}

public protocol LibraryTrackSortProperties {
  var albumTitle: String? { get }
  var artistName: String? { get }
  var discNumber: Int? { get }
  var duration: TimeInterval? { get }
  var lastPlayedDate: Date? { get }
  var libraryAddedDate: Date? { get }
  var playCount: Int? { get }
  var title: String { get }
  var trackNumber: Int? { get }
}
