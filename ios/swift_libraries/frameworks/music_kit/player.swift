// The music players. Their queue and settings are kept, and nothing ever plays.
//
// Used by programs that would play Apple Music behind their own screens.
// Uses the queue of `player_queue.swift`.
//
// Main parts, in order: the player, its state and choices, then the app's and the system's player.

import Combine
import Foundation
import Observation

/// What a player would refuse with: the media library may not be used.
func playbackRefused() -> NSError {
    return NSError(domain: "MPErrorDomain", code: 1)
}

public class MusicPlayer {
    public final let state = MusicPlayer.State()

    var queued: MusicPlayer.Queue
    private var position: TimeInterval = 0

    init(queued: MusicPlayer.Queue) { self.queued = queued }

    public var isPreparedToPlay: Bool { return false }

    public func prepareToPlay() async throws { throw playbackRefused() }
    public func play() async throws { throw playbackRefused() }
    public func pause() {}
    public func stop() {}

    public var playbackTime: TimeInterval {
        get { return position }
        set { position = max(0, newValue) }
    }

    public func beginSeekingForward() {}
    public func beginSeekingBackward() {}
    public func endSeeking() {}

    public func skipToNextEntry() async throws {
        queued.step(by: 1)
        position = 0
    }

    public func restartCurrentEntry() { position = 0 }

    public func skipToPreviousEntry() async throws {
        queued.step(by: -1)
        position = 0
    }
}

extension MusicPlayer {
    public enum PlaybackStatus: Equatable, Hashable, Sendable {
        case stopped
        case playing
        case paused
        case interrupted
        case seekingForward
        case seekingBackward
    }
}

extension MusicPlayer {
    public enum RepeatMode: Sendable {
        case none
        case one
        case all
    }
}

extension MusicPlayer {
    public enum ShuffleMode: Sendable {
        case off
        case songs
    }
}

extension MusicPlayer {
    public class State: ObservableObject {
        private let registrar = ObservationRegistrar()
        private let changes = ObservableObjectPublisher()
        private var repeating: MusicPlayer.RepeatMode?
        private var shuffling: MusicPlayer.ShuffleMode?
        private var rate: Float = 1

        init() {}

        public var playbackStatus: MusicPlayer.PlaybackStatus { return .stopped }

        public var playbackRate: Float {
            get {
                registrar.access(self, keyPath: \.playbackRate)
                return rate
            }
            set {
                changes.send()
                registrar.withMutation(of: self, keyPath: \.playbackRate) { rate = newValue }
            }
        }

        public var repeatMode: MusicPlayer.RepeatMode? {
            get {
                registrar.access(self, keyPath: \.repeatMode)
                return repeating
            }
            set {
                changes.send()
                registrar.withMutation(of: self, keyPath: \.repeatMode) { repeating = newValue }
            }
        }

        public var shuffleMode: MusicPlayer.ShuffleMode? {
            get {
                registrar.access(self, keyPath: \.shuffleMode)
                return shuffling
            }
            set {
                changes.send()
                registrar.withMutation(of: self, keyPath: \.shuffleMode) { shuffling = newValue }
            }
        }

        public var audioVariant: AudioVariant? { return nil }

        public var objectWillChange: AnyPublisher<Void, Never> { return changes.eraseToAnyPublisher() }
    }
}

extension MusicPlayer.State: Observable {}

extension MusicPlayer {
    public enum Transition: Equatable, Hashable, Sendable {
        case none
        case crossfade(options: MusicPlayer.Transition.CrossfadeOptions)

        public static let crossfade = MusicPlayer.Transition.crossfade(options: CrossfadeOptions())

        public static func crossfade(duration: TimeInterval?) -> MusicPlayer.Transition {
            return .crossfade(options: CrossfadeOptions(duration: duration))
        }
    }
}

extension MusicPlayer.Transition: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        switch self {
        case .none: return "none"
        case .crossfade(let options): return "crossfade(\(options))"
        }
    }
    public var debugDescription: String { return description }
}

extension MusicPlayer.Transition {
    public struct CrossfadeOptions: Equatable, Hashable, Sendable {
        private let duration: TimeInterval?

        public init(duration: TimeInterval? = nil) { self.duration = duration }
    }
}

extension MusicPlayer.Transition.CrossfadeOptions: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        return "CrossfadeOptions(duration: \(duration.map { String($0) } ?? "automatic"))"
    }
    public var debugDescription: String { return description }
}

public class ApplicationMusicPlayer: MusicPlayer {
    nonisolated(unsafe) public static let shared = ApplicationMusicPlayer()

    private var chosen = MusicPlayer.Transition.none

    private init() { super.init(queued: ApplicationMusicPlayer.Queue(entries: [], start: nil)) }

    public var queue: ApplicationMusicPlayer.Queue {
        get {
            // The player only ever holds queues of its own kind.
            return (queued as? ApplicationMusicPlayer.Queue) ?? ApplicationMusicPlayer.Queue(entries: [], start: nil)
        }
        set { queued = newValue }
    }

    public var transition: MusicPlayer.Transition {
        get { return chosen }
        set { chosen = newValue }
    }
}

public class SystemMusicPlayer: MusicPlayer {
    nonisolated(unsafe) public static let shared = SystemMusicPlayer()

    private init() { super.init(queued: MusicPlayer.Queue(entries: [], start: nil)) }

    public var queue: MusicPlayer.Queue {
        get { return queued }
        set { queued = newValue }
    }
}
