// Asset packs on an iPhone that no server hands any to: the list is empty and every file is missing.
//
// Used by programs that fetch parts of themselves after installing.
// Uses nothing: there is no server to ask, so nothing is ever downloaded.
//
// Main parts, in order: a pack, the errors, the manager, the downloader extension.

@_exported import BackgroundAssets
import Foundation
import System

public struct AssetPack: Identifiable, Hashable, Encodable, Sendable, CustomStringConvertible {
    public struct Status: OptionSet, Sendable {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }

        public static let downloadAvailable = Status(rawValue: 1 << 0)
        public static let updateAvailable = Status(rawValue: 1 << 1)
        public static let upToDate = Status(rawValue: 1 << 2)
        public static let outOfDate = Status(rawValue: 1 << 3)
        public static let obsolete = Status(rawValue: 1 << 4)
        public static let downloading = Status(rawValue: 1 << 5)
        public static let downloaded = Status(rawValue: 1 << 6)
    }

    public let id: String
    public let downloadSize: Int
    public let version: Int
    public let language: Locale.Language?
    public let userInfo: Data?

    public var description: String { return "AssetPack \(id) version \(version)" }
}

public enum ManagedBackgroundAssetsError: CustomStringConvertible, LocalizedError {
    case assetPackNotFound(withID: String)
    case fileNotFound(at: FilePath)

    public var description: String {
        switch self {
        case .assetPackNotFound(let id): return "There is no asset pack named \(id)."
        case .fileNotFound(let path): return "No asset pack holds \(path.string)."
        }
    }

    public var errorDescription: String? { return description }
}

public actor AssetPackManager {
    public enum DownloadStatusUpdate: CustomStringConvertible, Sendable {
        case began(AssetPack)
        case paused(AssetPack)
        case downloading(AssetPack, Progress)
        case finished(AssetPack)
        case failed(AssetPack, any Error)

        public var description: String {
            switch self {
            case .began(let pack): return "Began downloading \(pack.id)"
            case .paused(let pack): return "Paused downloading \(pack.id)"
            case .downloading(let pack, let progress):
                // The program makes the progress, so its fraction may be anything.
                let fraction = progress.fractionCompleted
                let percent = fraction.isFinite ? Int(min(max(fraction, 0), 1) * 100) : 0
                return "Downloading \(pack.id): \(percent)%"
            case .finished(let pack): return "Finished downloading \(pack.id)"
            case .failed(let pack, let error): return "Could not download \(pack.id): \(error.localizedDescription)"
            }
        }
    }

    public struct LocalAvailabilityError: CustomStringConvertible, LocalizedError {
        public let successes: Set<AssetPack>
        public let failures: [AssetPack: any Error]

        public var description: String {
            let names = failures.keys.map { $0.id }.sorted().joined(separator: ", ")
            return "These asset packs are not available: \(names)."
        }

        public var errorDescription: String? { return description }
    }

    public static let shared = AssetPackManager()

    // No download ever starts, so the updates end at once.
    public let statusUpdates: some Sendable & AsyncSequence<DownloadStatusUpdate, Never> =
        AsyncStream<DownloadStatusUpdate> { $0.finish() }

    private nonisolated let lock = NSLock()
    private nonisolated(unsafe) var chosenLanguage: Locale.Language?

    public nonisolated var resolvedLanguage: Locale.Language? {
        get {
            lock.lock()
            defer { lock.unlock() }
            return chosenLanguage
        }
        set {
            lock.lock()
            defer { lock.unlock() }
            chosenLanguage = newValue
        }
    }

    public var locallyAvailableLanguages: [Locale.Language] {
        get async { return [] }
    }

    public var allAssetPacks: Set<AssetPack> {
        get async throws { return [] }
    }

    public func assetPack(withID id: String) async throws -> AssetPack {
        throw ManagedBackgroundAssetsError.assetPackNotFound(withID: id)
    }

    public func status(relativeTo assetPack: AssetPack) async throws -> AssetPack.Status {
        throw ManagedBackgroundAssetsError.assetPackNotFound(withID: assetPack.id)
    }

    public func status(ofAssetPackWithID assetPackID: String) async throws -> AssetPack.Status {
        throw ManagedBackgroundAssetsError.assetPackNotFound(withID: assetPackID)
    }

    public func localStatus(ofAssetPackWithID assetPackID: String) async -> AssetPack.Status { return [] }

    public nonisolated func assetPackIsAvailableLocally(withID assetPackID: String) -> Bool { return false }

    public func reconcilePreferredLanguages() async throws {}

    public func ensureLocalAvailability(
        of assetPack: AssetPack, requireLatestVersion shouldUpdate: Bool = false
    ) async throws {
        throw ManagedBackgroundAssetsError.assetPackNotFound(withID: assetPack.id)
    }

    public func ensureLocalAvailability(
        of assetPacks: Set<AssetPack>, requireLatestVersions shouldUpdate: Bool = false
    ) async throws {
        var failures: [AssetPack: any Error] = [:]
        for pack in assetPacks {
            failures[pack] = ManagedBackgroundAssetsError.assetPackNotFound(withID: pack.id)
        }
        if !failures.isEmpty { throw LocalAvailabilityError(successes: [], failures: failures) }
    }

    @_disfavoredOverload public func ensureLocalAvailability(of assetPack: AssetPack) async throws {
        throw ManagedBackgroundAssetsError.assetPackNotFound(withID: assetPack.id)
    }

    @discardableResult
    public func checkForUpdates() async throws -> (updatingIDs: Set<String>, removedIDs: Set<String>) {
        return ([], [])
    }

    public nonisolated func statusUpdates(
        forAssetPackWithID assetPackID: String
    ) -> some Sendable & AsyncSequence<DownloadStatusUpdate, Never> {
        return AsyncStream<DownloadStatusUpdate> { $0.finish() }
    }

    public nonisolated func contents(
        at path: FilePath, searchingInAssetPackWithID assetPackID: String? = nil,
        options: Data.ReadingOptions = .mappedIfSafe
    ) throws -> Data {
        throw ManagedBackgroundAssetsError.fileNotFound(at: path)
    }

    public nonisolated func contents(
        at path: FilePath, asLocalizedFor language: Locale.Language,
        options: Data.ReadingOptions = .mappedIfSafe
    ) throws -> Data {
        throw ManagedBackgroundAssetsError.fileNotFound(at: path)
    }

    public nonisolated func descriptor(
        for path: FilePath, searchingInAssetPackWithID assetPackID: String? = nil
    ) throws -> FileDescriptor {
        throw ManagedBackgroundAssetsError.fileNotFound(at: path)
    }

    public nonisolated func descriptor(
        for path: FilePath, asLocalizedFor language: Locale.Language
    ) throws -> FileDescriptor {
        throw ManagedBackgroundAssetsError.fileNotFound(at: path)
    }

    public nonisolated func url(for path: FilePath) throws -> URL {
        throw ManagedBackgroundAssetsError.fileNotFound(at: path)
    }

    public nonisolated func url(for path: FilePath, asLocalizedFor language: Locale.Language) throws -> URL {
        throw ManagedBackgroundAssetsError.fileNotFound(at: path)
    }

    public func remove(assetPackWithID assetPackID: String) async throws {
        throw ManagedBackgroundAssetsError.assetPackNotFound(withID: assetPackID)
    }
}

public protocol ManagedDownloaderExtension {
    func shouldDownload(_ assetPack: AssetPack) -> Bool
}

extension ManagedDownloaderExtension {
    public func shouldDownload(_ assetPack: AssetPack) -> Bool { return true }
}
