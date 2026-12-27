// The folder a game saves into, which Apple's cloud would keep in step across devices.
//
// Used by games that store their saves in a synced directory.
// Uses Foundation's file manager. Without an iCloud account the folder stays on this phone.
//
// Main parts, in order: the error domain, the directory's states and versions, then the directory.

@_exported import GameSave
import Foundation
import Observation
import UIKit

public let GameSaveErrorDomain: String = "GameSaveErrorDomain"

public class GameSaveSyncedDirectory: Identifiable, Equatable, @unchecked Sendable {
    public typealias ID = String

    public enum State: CustomStringConvertible {
        case ready(URL)
        case offline(URL)
        case local(URL)
        case syncing
        case conflicted(versions: [GameSaveSyncedDirectory.Version])
        case error(any Error)
        case closed

        public var description: String {
            switch self {
            case .ready(let url): "ready(\(url))"
            case .offline(let url): "offline(\(url))"
            case .local(let url): "local(\(url))"
            case .syncing: "syncing"
            case .conflicted(let versions): "conflicted(versions: \(versions))"
            case .error(let error): "error(\(error))"
            case .closed: "closed"
            }
        }
    }

    // A version only exists when two devices changed the same save, which needs the cloud.
    public class Version: Identifiable, CustomStringConvertible {
        public typealias ID = URL

        private let location: URL
        private let local: Bool
        private let computerName: String
        public var modifiedDate: Date

        init(url: URL, isLocal: Bool, savingComputer: String, modifiedDate: Date) {
            location = url
            local = isLocal
            computerName = savingComputer
            self.modifiedDate = modifiedDate
        }

        public var id: URL {
            location
        }

        public var isLocal: Bool {
            local
        }

        public var localizedNameOfSavingComputer: String {
            computerName
        }

        public var url: URL {
            location
        }

        public var description: String {
            "\(computerName), \(modifiedDate): \(location.path)"
        }
    }

    private let name: String
    private let registrar = ObservationRegistrar()
    private let lock = NSLock()
    private var current: State

    private init(name: String) {
        self.name = name
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let folder = support.appendingPathComponent("GameSave/\(name)", isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            current = .local(folder)
        } catch {
            current = .error(error)
        }
    }

    public var id: String {
        name
    }

    public static func == (lhs: GameSaveSyncedDirectory, rhs: GameSaveSyncedDirectory) -> Bool {
        lhs === rhs
    }

    public var state: GameSaveSyncedDirectory.State {
        registrar.access(self, keyPath: \.state)
        lock.lock()
        defer { lock.unlock() }
        return current
    }

    public class func openDirectory(containerIdentifier: String? = nil) -> GameSaveSyncedDirectory {
        let safe = containerIdentifier?.replacingOccurrences(of: "/", with: "_")
        return GameSaveSyncedDirectory(name: safe ?? "default")
    }

    public func triggerPendingUpload() async -> Bool {
        // Nothing can be uploaded without an account.
        false
    }

    public func resolveConflicts(with version: GameSaveSyncedDirectory.Version) {}

    public func finishSyncing(statusDisplay window: UIWindow) async {
        await finishSyncing()
    }

    // The folder is usable as soon as it is opened, so there is nothing to wait for.
    public func finishSyncing() async {}

    public func close() {
        registrar.withMutation(of: self, keyPath: \.state) {
            lock.lock()
            current = .closed
            lock.unlock()
        }
    }
}

extension GameSaveSyncedDirectory: nonisolated Observable {}
