// The player's own music library. An iPhone without permission for it refuses every change.
//
// Used by programs that add songs or make playlists.
// Uses nothing: no library is reached.
//
// Main parts, in order: the errors, then the library.

import Foundation

public class MusicLibrary {
    public static let shared = MusicLibrary()

    private init() {}

    public func add<MusicItemType>(_ item: MusicItemType) async throws where MusicItemType: MusicLibraryAddable {
        throw Error.permissionDenied
    }

    @discardableResult
    public func add<MusicItemType>(
        _ item: MusicItemType, to playlist: Playlist
    ) async throws -> Playlist where MusicItemType: MusicPlaylistAddable {
        throw Error.permissionDenied
    }

    @discardableResult
    public func createPlaylist(
        name: String, description: String? = nil, authorDisplayName: String? = nil
    ) async throws -> Playlist {
        throw Error.permissionDenied
    }

    @discardableResult
    public func createPlaylist<S, MusicPlaylistAddableType>(
        name: String, description: String? = nil, authorDisplayName: String? = nil, items: S
    ) async throws -> Playlist
    where
        S: Sequence, MusicPlaylistAddableType: MusicPlaylistAddable, MusicPlaylistAddableType == S.Element
    {
        throw Error.permissionDenied
    }

    @discardableResult
    public func edit(
        _ playlist: Playlist, name: String? = nil, description: String? = nil, authorDisplayName: String? = nil
    ) async throws -> Playlist {
        throw Error.permissionDenied
    }

    @discardableResult
    public func edit<S, MusicPlaylistAddableType>(
        _ playlist: Playlist, name: String? = nil, description: String? = nil, authorDisplayName: String? = nil,
        items: S
    ) async throws -> Playlist
    where
        S: Sequence, MusicPlaylistAddableType: MusicPlaylistAddable, MusicPlaylistAddableType == S.Element
    {
        throw Error.permissionDenied
    }
}

extension MusicLibrary {
    public enum Error: String, LocalizedError, Sendable, CustomStringConvertible {
        case unknown
        case permissionDenied
        case unableToAddItem
        case itemAlreadyAdded
        case playlistNotInLibrary
        case addToPlaylistFailed
        case createPlaylistFailed
        case editPlaylistFailed

        public var errorDescription: String? { return "The music library is not available: " + rawValue }
        public var failureReason: String? { return nil }
        public var recoverySuggestion: String? { return nil }
        public var helpAnchor: String? { return nil }
        public var description: String { return rawValue }
    }
}
