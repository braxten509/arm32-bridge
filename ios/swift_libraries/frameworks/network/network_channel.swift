// The awaitable connection: its state, and sending and receiving on streams and datagrams.
//
// Used by NetworkConnection and by QUIC's streams.
// Uses NWConnection of Swift's Network layer.
//
// Main parts, in order: fixed size numbers, the pipe under a channel, the channel, streams, datagrams.

import Dispatch
import Foundation
@_exported import Network

public protocol NetworkFixedWidthInteger: FixedWidthInteger {
    init(bigEndian: Self)

    var bigEndian: Self { get }
}

extension UInt8: NetworkFixedWidthInteger {}
extension UInt16: NetworkFixedWidthInteger {}
extension UInt32: NetworkFixedWidthInteger {}
extension UInt64: NetworkFixedWidthInteger {}
extension Int8: NetworkFixedWidthInteger {}
extension Int16: NetworkFixedWidthInteger {}
extension Int32: NetworkFixedWidthInteger {}
extension Int64: NetworkFixedWidthInteger {}

/// What one receive call brought in.
struct NetworkDelivery {
    let data: Data?
    let context: NWConnection.ContentContext?
    let complete: Bool
}

/// One connection, with its calls made awaitable.
final class NetworkPipe: @unchecked Sendable {
    let connection: NWConnection
    private let queue = DispatchQueue(label: "NetworkPipe")
    private let lock = NSLock()
    private var started = false
    private var watchers: [(NWConnection.State) -> Void] = []

    init(_ connection: NWConnection) {
        self.connection = connection
        connection.stateUpdateHandler = { [weak self] state in
            self?.watchers.forEach { $0(state) }
        }
    }

    func start() {
        lock.lock()
        defer { lock.unlock() }
        if started { return }
        started = true
        connection.start(queue: queue)
    }

    func watch(_ watcher: @escaping (NWConnection.State) -> Void) {
        queue.async {
            self.watchers.append(watcher)
            if self.connection.state != .setup { watcher(self.connection.state) }
        }
        start()
    }

    func send(_ content: Data?, _ context: NWConnection.ContentContext, complete: Bool) async throws {
        start()
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            connection.send(
                content: content, contentContext: context, isComplete: complete,
                completion: .contentProcessed { error in
                    if let error = error {
                        continuation.resume(throwing: error)
                    } else {
                        continuation.resume()
                    }
                }
            )
        }
    }

    func post(_ content: Data?, _ context: NWConnection.ContentContext, complete: Bool) {
        start()
        connection.send(content: content, contentContext: context, isComplete: complete, completion: .idempotent)
    }

    private func delivery(
        _ ask: (@escaping (Data?, NWConnection.ContentContext?, Bool, NWError?) -> Void) -> Void
    ) async throws -> NetworkDelivery {
        start()
        let connection = self.connection
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<NetworkDelivery, Error>) in
                ask { data, context, complete, error in
                    if let error = error, data == nil {
                        continuation.resume(throwing: error)
                    } else {
                        let got = NetworkDelivery(data: data, context: context, complete: complete)
                        continuation.resume(returning: got)
                    }
                }
            }
        } onCancel: {
            connection.cancel()
        }
    }

    func receive(atLeast: Int, atMost: Int) async throws -> NetworkDelivery {
        try await delivery { completion in
            connection.receive(minimumIncompleteLength: atLeast, maximumLength: atMost, completion: completion)
        }
    }

    func receiveMessage() async throws -> NetworkDelivery {
        try await delivery { completion in
            connection.receiveMessage(completion: completion)
        }
    }

    /// Exactly so many bytes; nil when the stream ended before the first of them.
    func receiveExactly(_ count: Int) async throws -> Data? {
        if count == 0 { return Data() }
        let got = try await receive(atLeast: count, atMost: count)
        let data = got.data ?? Data()
        if data.isEmpty && got.complete { return nil }
        if data.count != count { throw NWError.posix(.ECONNRESET) }
        return data
    }
}

/// Turns callbacks into calls of an asynchronous handler, one after the other.
func orderedDelivery<Value>(_ deliver: @escaping @Sendable (Value) async -> Void) -> (Value) -> Void {
    let (values, continuation) = AsyncStream<Value>.makeStream()
    Task {
        for await value in values {
            await deliver(value)
        }
    }
    return { continuation.yield($0) }
}

/// What a received piece of a stream or a datagram says about itself.
protocol NetworkChunkMetadata {
    static func received(_ other: [NWProtocolMetadata], ended: Bool) -> Any
}

extension TCP: NetworkChunkMetadata {
    static func received(_ other: [NWProtocolMetadata], ended: Bool) -> Any {
        Metadata(endOfStream: ended, other: other)
    }
}

extension TLS: NetworkChunkMetadata {
    static func received(_ other: [NWProtocolMetadata], ended: Bool) -> Any {
        Metadata(endOfStream: ended, other: other)
    }
}

extension QUICStream: NetworkChunkMetadata {
    static func received(_ other: [NWProtocolMetadata], ended: Bool) -> Any {
        Metadata(endOfStream: ended, other: other)
    }
}

extension UDP: NetworkChunkMetadata {
    static func received(_ other: [NWProtocolMetadata], ended: Bool) -> Any { Metadata(other: other) }
}

extension DTLS: NetworkChunkMetadata {
    static func received(_ other: [NWProtocolMetadata], ended: Bool) -> Any { Metadata(other: other) }
}

extension QUICDatagram: NetworkChunkMetadata {
    static func received(_ other: [NWProtocolMetadata], ended: Bool) -> Any { Metadata(other: other) }
}

public class NetworkChannel<ApplicationProtocol>: CustomDebugStringConvertible, @unchecked Sendable
where ApplicationProtocol: NetworkProtocolOptions {
    public enum State: Equatable, Sendable {
        case setup
        case waiting(NWError)
        case preparing
        case ready
        case failed(NWError)
        case cancelled

        init(_ state: NWConnection.State) {
            switch state {
            case .setup: self = .setup
            case .waiting(let error): self = .waiting(error)
            case .preparing: self = .preparing
            case .ready: self = .ready
            case .failed(let error): self = .failed(error)
            case .cancelled: self = .cancelled
            }
        }
    }

    let channelPipe: NetworkPipe?
    let top: ApplicationProtocol?
    private let settings: NWParameters
    private let identifier = UUID().uuidString

    init(pipe: NetworkPipe?, top: ApplicationProtocol?, parameters: NWParameters) {
        channelPipe = pipe
        self.top = top
        settings = parameters
    }

    deinit {
        channelPipe?.connection.cancel()
    }

    /// The pipe of a channel that carries data itself, which all but a whole QUIC connection do.
    var pipe: NetworkPipe { channelPipe! }

    public static func == (
        lhs: NetworkChannel<ApplicationProtocol>, rhs: NetworkChannel<ApplicationProtocol>
    ) -> Bool {
        lhs === rhs
    }

    public func hash(into hasher: inout Hasher) { hasher.combine(identifier) }

    public var id: String { identifier }

    public var debugDescription: String { "NetworkChannel \(identifier) \(state)" }

    func currentState() -> State {
        channelPipe.map { State($0.connection.state) } ?? .setup
    }

    public var state: State { currentState() }

    public var maximumDatagramSize: Int { channelPipe?.connection.maximumDatagramSize ?? 0 }

    public var parameters: NWParameters { settings }

    public func metadata(definition: NWProtocolDefinition) -> NWProtocolMetadata? {
        guard let connection = channelPipe?.connection else { return nil }
        let found: nw_protocol_metadata_t? = nw_connection_copy_protocol_metadata(connection.nw, definition.nw)
        return found.map(specificMetadata)
    }

    public func establishmentReport() async throws -> NWConnection.EstablishmentReport {
        guard let connection = channelPipe?.connection else { throw NWError.posix(.ENOTCONN) }
        let report = await withCheckedContinuation { continuation in
            connection.requestEstablishmentReport(queue: .global()) { continuation.resume(returning: $0) }
        }
        guard let found = report else { throw NWError.posix(.ENOTCONN) }
        return found
    }

    public func dataTransferReport() async throws -> NWConnection.DataTransferReport {
        guard let connection = channelPipe?.connection else { throw NWError.posix(.ENOTCONN) }
        let pending = connection.startDataTransferReport()
        return await withCheckedContinuation { continuation in
            pending.collect(queue: .global()) { continuation.resume(returning: $0) }
        }
    }

    func outgoing(_ metadata: [NWProtocolMetadata], final: Bool) -> NWConnection.ContentContext {
        if metadata.isEmpty { return final ? .finalMessage : .defaultMessage }
        return NWConnection.ContentContext(identifier: "message", isFinal: final, metadata: metadata)
    }

    func chunk<Metadata>(_ got: NetworkDelivery) -> (content: Data, metadata: Metadata) {
        let kind = ApplicationProtocol.self as! NetworkChunkMetadata.Type
        let made = kind.received(got.context?.protocolMetadata ?? [], ended: got.complete)
        return (content: got.data ?? Data(), metadata: made as! Metadata)
    }
}

extension NetworkChannel: Identifiable, Hashable {
    public typealias ID = String
}

extension NetworkChannel where ApplicationProtocol: StreamProtocol {
    public func send<Content>(
        _ content: Content, endOfStream: Bool = false,
        @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) async throws where Content: DataProtocol {
        try await pipe.send(Data(content), outgoing(builder(), final: endOfStream), complete: true)
    }

    public func send<Value>(
        _ value: Value, endOfStream: Bool = false,
        @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) async throws where Value: NetworkFixedWidthInteger {
        let bytes = withUnsafeBytes(of: value.bigEndian) { Data($0) }
        try await pipe.send(bytes, outgoing(builder(), final: endOfStream), complete: true)
    }

    public func sendIdempotent<Content>(
        _ content: Content, endOfStream: Bool = false,
        @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) where Content: DataProtocol {
        pipe.post(Data(content), outgoing(builder(), final: endOfStream), complete: true)
    }

    public func sendIdempotent<Value>(
        _ value: Value, endOfStream: Bool = false,
        @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) where Value: NetworkFixedWidthInteger {
        let bytes = withUnsafeBytes(of: value.bigEndian) { Data($0) }
        pipe.post(bytes, outgoing(builder(), final: endOfStream), complete: true)
    }

    public func receive(atLeast: Int = 1, atMost: Int) async throws -> ApplicationProtocol.Message<Data> {
        chunk(try await pipe.receive(atLeast: atLeast, atMost: atMost))
    }

    public func receive(exactly: Int) async throws -> ApplicationProtocol.Message<Data> {
        let got = try await pipe.receive(atLeast: exactly, atMost: exactly)
        if got.data?.count ?? 0 != exactly { throw NWError.posix(.ECONNRESET) }
        return chunk(got)
    }

    public func receive<Value>(as type: Value.Type) async throws -> ApplicationProtocol.Message<Value>
    where Value: NetworkFixedWidthInteger {
        let size = MemoryLayout<Value>.size
        let got = try await pipe.receive(atLeast: size, atMost: size)
        guard let data = got.data, data.count == size else { throw NWError.posix(.ECONNRESET) }
        let number = Value(bigEndian: data.withUnsafeBytes { $0.loadUnaligned(as: Value.self) })
        let whole: (content: Data, metadata: ApplicationProtocol.Metadata) = chunk(got)
        return (content: number, metadata: whole.metadata)
    }
}

extension NetworkChannel where ApplicationProtocol: DatagramProtocol {
    public func send<Content>(
        _ content: Content, @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) async throws where Content: DataProtocol {
        try await pipe.send(Data(content), outgoing(builder(), final: false), complete: true)
    }

    public func receive() async throws -> ApplicationProtocol.Message<Data> {
        chunk(try await pipe.receiveMessage())
    }
}

extension NetworkChannel where ApplicationProtocol == QUICStream {
    private func watchPath(_ install: (NWConnection) -> Void) -> Self {
        install(pipe.connection)
        pipe.start()
        return self
    }

    @discardableResult
    public func onPathUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            _ connection: Self, _ newPath: NWPath
        ) -> Void
    ) -> Self {
        let deliver = orderedDelivery { [weak self] (path: NWPath) in
            if let self = self { await handler(self, path) }
        }
        return watchPath { $0.pathUpdateHandler = { deliver($0) } }
    }

    @discardableResult
    public func onViabilityUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            _ connection: Self, _ newViable: Bool
        ) -> Void
    ) -> Self {
        let deliver = orderedDelivery { [weak self] (viable: Bool) in
            if let self = self { await handler(self, viable) }
        }
        return watchPath { $0.viabilityUpdateHandler = { deliver($0) } }
    }

    @discardableResult
    public func onBetterPathUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            _ connection: Self, _ newValue: Bool
        ) -> Void
    ) -> Self {
        let deliver = orderedDelivery { [weak self] (better: Bool) in
            if let self = self { await handler(self, better) }
        }
        return watchPath { $0.betterPathUpdateHandler = { deliver($0) } }
    }
}
