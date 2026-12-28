// Notices about what someone did in a session, such as pausing or changing the queue.
//
// Used by media programs that tell the call what happened.
// Uses the session types. Nobody else is in a session, so a notice is shown to no one.
//
// Main parts, in order: the notice, its actions, then the older form of it.

import Foundation

public struct GroupSessionEvent {
    public let originator: Participant
    public let action: GroupSessionEvent.Action
    public let url: URL?

    public init(originator: Participant, action: GroupSessionEvent.Action, url: URL?) {
        (self.originator, self.action, self.url) = (originator, action, url)
    }
}

extension GroupSessionEvent {
    public struct Action {
        fileprivate let name: String

        public static let play = Action(name: "play")
        public static let pause = Action(name: "pause")
        public static let seek = Action(name: "seek")

        public static func skip(item: String) -> Action { return Action(name: "skip " + item) }
    }
}

extension GroupSessionEvent.Action {
    public struct QueueChange {
        public struct Item {
            fileprivate let name: String

            public static func song(_ name: String) -> Item { return Item(name: "song " + name) }
            public static func container(_ name: String) -> Item { return Item(name: "container " + name) }
        }

        fileprivate let name: String

        public static func setUpNext(_ item: Item) -> QueueChange { return QueueChange(name: "next " + item.name) }
        public static func added(_ item: Item) -> QueueChange { return QueueChange(name: "added " + item.name) }
    }

    public static let updatedQueue = GroupSessionEvent.Action(name: "updatedQueue")

    public static func updatedQueue(_ change: QueueChange) -> GroupSessionEvent.Action {
        return GroupSessionEvent.Action(name: "updatedQueue " + change.name)
    }
}

extension GroupSession {
    // The system would show the notice to the others in the call.
    public func showNotice(_ event: GroupSessionEvent) {}
}

extension GroupSession {
    public struct Event {
        public let originator: Participant
        fileprivate let words: String
    }

    public func postEvent(_ event: GroupSession<ActivityType>.Event) {}
}

extension GroupSession.Event {
    public var localizedDescription: String { return words }

    public init(originator: Participant, localizedDescription: String) {
        self.originator = originator
        words = localizedDescription
    }
}
