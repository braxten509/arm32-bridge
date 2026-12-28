// A shared session. No session ever starts, so no program is ever handed one.
//
// Used by games that would follow a session after it starts.
// Uses async sequences that stay quiet until the listening task is cancelled.
//
// Main parts, in order: participants, the session and its states, then the sequence of sessions.

import AVFoundation
import Combine
import Foundation

public struct Participant: Hashable, Identifiable, Sendable {
    public let id: UUID
}

extension Participant: CustomStringConvertible {
    public var description: String { return "Participant(\(id))" }
}

public enum Participants: Sendable {
    case all
    case only(Set<Participant>)
}

extension Participants {
    public static func only(_ participant: Participant) -> Participants { return .only(Set([participant])) }
}

public final class GroupSession<ActivityType>: ObservableObject where ActivityType: GroupActivity {
    public enum State: Sendable {
        case waiting
        case joined
        case invalidated(reason: any Error)
    }

    public let id: UUID
    @Published public internal(set) var state: GroupSession<ActivityType>.State = .waiting
    @Published public var activity: ActivityType
    @Published public internal(set) var activeParticipants: Set<Participant> = []
    public let localParticipant: Participant
    public let sceneSessionIdentifier: String?
    public let isLocallyInitiated: Bool

    init(activity: ActivityType) {
        self.activity = activity
        id = UUID()
        localParticipant = Participant(id: UUID())
        sceneSessionIdentifier = nil
        isLocallyInitiated = true
    }

    public func join() {
        guard case .waiting = state else { return }
        activeParticipants = [localParticipant]
        state = .joined
    }

    public func leave() { invalidate() }

    public func end() { invalidate() }

    private func invalidate() {
        if case .invalidated = state { return }
        activeParticipants = []
        state = .invalidated(reason: CancellationError())
    }

    // The request is for the system to show the app to the call; there is none to show it to.
    public func requestForegroundPresentation() {}
}

extension GroupSession.State: Equatable {
    public static func == (lhs: GroupSession<ActivityType>.State, rhs: GroupSession<ActivityType>.State) -> Bool {
        switch (lhs, rhs) {
        case (.waiting, .waiting), (.joined, .joined): return true
        case (.invalidated(let first), .invalidated(let second)):
            return String(reflecting: first) == String(reflecting: second)
        default: return false
        }
    }
}

extension GroupSession: CustomStringConvertible {
    public var description: String { return "GroupSession(\(id), \(state))" }
}

extension GroupSession {
    public struct Sessions: AsyncSequence {
        public typealias Element = GroupSession<ActivityType>

        public struct Iterator: AsyncIteratorProtocol {
            private var quiet: AsyncStream<Void>.Iterator

            init() { quiet = AsyncStream<Void> { _ in }.makeAsyncIterator() }

            public mutating func next() async -> GroupSession<ActivityType>? {
                _ = await quiet.next()
                return nil
            }
        }

        public func makeAsyncIterator() -> Iterator { return Iterator() }
    }
}

extension GroupSession.Sessions: Sendable where ActivityType: Sendable {}
extension GroupSession.Sessions.Iterator: @unchecked Sendable where ActivityType: Sendable {}

extension AVPlaybackCoordinator {
    // Playback is kept in step with the other people in the session. There are none.
    public func coordinateWithSession<T>(_ session: GroupSession<T>) where T: GroupActivity {}
}
