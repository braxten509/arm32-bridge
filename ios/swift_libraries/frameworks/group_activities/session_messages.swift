// Messages between the people in a session. Nobody else is there, so sending ends well.
//
// Used by games that would keep their state in step over a call.
// Uses the session types.
//
// Main parts, in order: the messenger, sending, then the sequence of received messages.

import Foundation

public protocol CustomMessageIdentifiable {
    static var messageIdentifier: String { get }
}

public final class GroupSessionMessenger: @unchecked Sendable {
    public let deliveryMode: GroupSessionMessenger.DeliveryMode

    public init<Activity>(session: GroupSession<Activity>) where Activity: GroupActivity {
        deliveryMode = .reliable
    }

    public init<Activity>(
        session: GroupSession<Activity>, deliveryMode: GroupSessionMessenger.DeliveryMode
    ) where Activity: GroupActivity {
        self.deliveryMode = deliveryMode
    }
}

extension GroupSessionMessenger {
    public enum DeliveryMode: Sendable {
        case reliable
        case unreliable
    }

    public struct MessageContext: Sendable {
        public var source: Participant
    }
}

extension GroupSessionMessenger.DeliveryMode: Equatable {}
extension GroupSessionMessenger.DeliveryMode: Hashable {}

extension GroupSessionMessenger {
    public func send<Message>(
        _ value: Message, to participants: Participants = .all, completion: @escaping ((any Error)?) -> Void
    ) where Message: Decodable, Message: Encodable {
        var problem: (any Error)?
        do { _ = try JSONEncoder().encode(value) } catch { problem = error }
        DispatchQueue.main.async { completion(problem) }
    }

    public func send(
        _ value: Data, to participants: Participants = .all, completion: @escaping ((any Error)?) -> Void
    ) {
        DispatchQueue.main.async { completion(nil) }
    }

    public func send<Message>(_ value: Message, to participants: Participants = .all) async throws
    where Message: Decodable, Message: Encodable {
        _ = try JSONEncoder().encode(value)
    }

    public func send(_ value: Data, to participants: Participants = .all) async throws {}
}

extension GroupSessionMessenger {
    public struct Messages<Message>: AsyncSequence where Message: Decodable, Message: Encodable {
        public typealias Element = (Message, GroupSessionMessenger.MessageContext)

        public struct Iterator: AsyncIteratorProtocol {
            private var quiet: AsyncStream<Void>.Iterator

            init() { quiet = AsyncStream<Void> { _ in }.makeAsyncIterator() }

            public mutating func next() async -> (Message, GroupSessionMessenger.MessageContext)? {
                _ = await quiet.next()
                return nil
            }
        }

        public func makeAsyncIterator() -> Iterator { return Iterator() }
    }

    public func messages<Message>(of type: Message.Type) -> GroupSessionMessenger.Messages<Message>
    where Message: Decodable, Message: Encodable {
        return Messages<Message>()
    }

    public func messages(of type: Data.Type) -> GroupSessionMessenger.Messages<Data> {
        return Messages<Data>()
    }
}

extension GroupSessionMessenger.Messages: Sendable where Message: Sendable {}
extension GroupSessionMessenger.Messages.Iterator: @unchecked Sendable where Message: Sendable {}
