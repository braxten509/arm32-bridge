// Holds one side of an XPC conversation, its messages and its errors.
//
// Used by games whose code mentions XPC sessions.
// Uses Dispatch for delivery; an iPhone game has no service it could reach, so every send fails.
//
// Main parts, in order: errors, received messages, session setup, and sending.

import Darwin
import Dispatch

public struct XPCRichError: Error, Sendable, CustomDebugStringConvertible {
    let reason: String

    public var canRetry: Bool { false }
    public var debugDescription: String { reason }
}

public struct XPCReceivedMessage {
    let message: XPCDictionary
    let answer: ((XPCDictionary) -> Void)?
    let waits: Bool

    public func decode<Value: Decodable>(as type: Value.Type = Value.self) throws -> Value {
        try decodeMessage(message)
    }

    public func reply<Message: Encodable>(_ object: Message) {
        guard let answer, let coded = try? encodeMessage(object) else { return }
        answer(coded)
    }

    @preconcurrency public func handoffReply(
        to queue: DispatchQueue, _ continuation: @escaping @Sendable () -> Void
    ) -> (any Encodable)? {
        queue.async(execute: continuation)
        return nil
    }

    public var expectsReply: Bool { answer != nil }
    public var isSync: Bool { waits }
}

public class XPCSession: CustomDebugStringConvertible, @unchecked Sendable {
    public struct InitializationOptions: OptionSet, Sendable {
        public let rawValue: UInt64
        public init(rawValue: UInt64) { self.rawValue = rawValue }
        public static let none = Self(rawValue: 0)
        public static let inactive = Self(rawValue: 1 << 0)
        public static let privileged = Self(rawValue: 1 << 1)
    }

    private let lock: UnsafeMutablePointer<os_unfair_lock_s>
    private var queue = DispatchQueue(label: "gamebridge.xpc.session")
    private var messageHandler: ((XPCReceivedMessage) -> XPCDictionary?)?
    private var cancellationHandler: ((XPCRichError) -> Void)?
    private var cancellationReason: String?

    init() {
        lock = .allocate(capacity: 1)
        lock.initialize(to: os_unfair_lock_s())
    }

    deinit { lock.deallocate() }

    private func locked<Result>(_ body: () -> Result) -> Result {
        os_unfair_lock_lock(lock)
        defer { os_unfair_lock_unlock(lock) }
        return body()
    }

    private var unreachable: XPCRichError {
        XPCRichError(reason: locked { cancellationReason } ?? "Connection invalid")
    }

    private func deliver(_ body: @escaping () -> Void) {
        locked { queue }.async(execute: body)
    }

    @preconcurrency public func setIncomingMessageHandler(
        _ incomingMessageHandler: @escaping @Sendable (XPCDictionary) -> XPCDictionary?
    ) {
        locked { messageHandler = { incomingMessageHandler($0.message) } }
    }

    @preconcurrency public func setIncomingMessageHandler<Message: Decodable>(
        _ incomingMessageHandler: @escaping @Sendable (Message) -> (any Encodable)?
    ) {
        locked {
            messageHandler = { received in
                guard let message: Message = try? received.decode(),
                    let answer = incomingMessageHandler(message)
                else { return nil }
                return try? encodeMessage(answer)
            }
        }
    }

    @preconcurrency public func setIncomingMessageHandler(
        _ incomingMessageHandler: @escaping @Sendable (XPCReceivedMessage) -> (any Encodable)?
    ) {
        locked {
            messageHandler = { received in
                incomingMessageHandler(received).flatMap { try? encodeMessage($0) }
            }
        }
    }

    @preconcurrency public func setCancellationHandler(
        _ cancellationHandler: @escaping @Sendable (XPCRichError) -> Void
    ) {
        locked { self.cancellationHandler = cancellationHandler }
    }

    public func setTargetQueue(_ targetQueue: DispatchQueue) {
        locked { queue = targetQueue }
    }

    public func activate() throws {
        if locked({ cancellationReason }) != nil { throw unreachable }
    }

    public func cancel(reason: String) {
        let handler: ((XPCRichError) -> Void)? = locked {
            guard cancellationReason == nil else { return nil }
            cancellationReason = reason
            messageHandler = nil
            return cancellationHandler
        }
        if let handler { deliver { handler(XPCRichError(reason: reason)) } }
    }

    public func send(message: XPCDictionary) throws { throw unreachable }

    public func send<Message: Encodable>(_ message: Message) throws {
        _ = try encodeMessage(message)
        throw unreachable
    }

    public func sendSync(message: XPCDictionary) throws -> XPCDictionary { throw unreachable }

    public func sendSync<Message: Encodable, Reply: Decodable>(_ message: Message) throws -> Reply {
        _ = try encodeMessage(message)
        throw unreachable
    }

    public func sendSync<Message: Encodable>(_ message: Message) throws -> XPCReceivedMessage {
        _ = try encodeMessage(message)
        throw unreachable
    }

    @preconcurrency public func send(
        message: XPCDictionary,
        replyHandler: @escaping @Sendable (Result<XPCDictionary, XPCRichError>) -> Void
    ) {
        let error = unreachable
        deliver { replyHandler(.failure(error)) }
    }

    @preconcurrency public func send<Message: Encodable, Reply: Decodable>(
        _ message: Message, replyHandler: @escaping @Sendable (Result<Reply, any Error>) -> Void
    ) throws {
        _ = try encodeMessage(message)
        let error = unreachable
        deliver { replyHandler(.failure(error)) }
    }

    @preconcurrency public func send<Message: Encodable>(
        _ message: Message,
        replyHandler: @escaping @Sendable (Result<XPCReceivedMessage, XPCRichError>) -> Void
    ) throws {
        _ = try encodeMessage(message)
        let error = unreachable
        deliver { replyHandler(.failure(error)) }
    }

    public var debugDescription: String {
        "XPCSession(\(locked { cancellationReason == nil } ? "not connected" : "cancelled"))"
    }
}
