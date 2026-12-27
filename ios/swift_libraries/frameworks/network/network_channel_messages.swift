// Sending and receiving whole messages: WebSocket, tagged values, coded values, a game's own framer.
//
// Used by NetworkConnection and by QUIC's datagrams.
// Uses the pipe under a channel, and the nw_ws and nw_framer calls.
//
// Main parts, in order: where messages come from, the message stream, WebSocket, tagged, coded, framed.

import Dispatch
import Foundation
@_exported import Network

/// One whole message with what came with it.
struct NetworkArrival {
    let content: Any
    let metadata: Any
}

/// A protocol layer that can take the next whole message off a connection; nil when there is none left.
protocol NetworkMessageSource {
    func nextMessage(from pipe: NetworkPipe) async throws -> NetworkArrival?
}

/// A message as a whole datagram, for the layers that add nothing of their own.
private func nextDatagram(
    from pipe: NetworkPipe, metadata: ([NWProtocolMetadata]) -> Any
) async throws -> NetworkArrival? {
    let got = try await pipe.receiveMessage()
    if got.data == nil && got.complete { return nil }
    return NetworkArrival(content: got.data ?? Data(), metadata: metadata(got.context?.protocolMetadata ?? []))
}

extension UDP: NetworkMessageSource {
    func nextMessage(from pipe: NetworkPipe) async throws -> NetworkArrival? {
        try await nextDatagram(from: pipe) { Metadata(other: $0) }
    }
}

extension DTLS: NetworkMessageSource {
    func nextMessage(from pipe: NetworkPipe) async throws -> NetworkArrival? {
        try await nextDatagram(from: pipe) { Metadata(other: $0) }
    }
}

extension QUICDatagram: NetworkMessageSource {
    func nextMessage(from pipe: NetworkPipe) async throws -> NetworkArrival? {
        try await nextDatagram(from: pipe) { Metadata(other: $0) }
    }
}

private func contextMetadata(
    _ context: NWConnection.ContentContext?, _ definition: NWProtocolDefinition
) -> nw_protocol_metadata_t? {
    guard let context = context else { return nil }
    let found: nw_protocol_metadata_t? = nw_content_context_copy_protocol_metadata(context.nw, definition.nw)
    return found
}

private func webSocketMetadata(_ got: NetworkDelivery) -> WebSocket.Metadata {
    let found = contextMetadata(got.context, NWProtocolWebSocket.definition).map {
        NWProtocolWebSocket.Metadata($0)
    }
    return WebSocket.Metadata(
        opcode: found?.opcode ?? .binary, closeCode: found?.opcode == .close ? found?.closeCode : nil,
        isComplete: got.complete, lastMessage: found?.opcode == .close,
        other: got.context?.protocolMetadata ?? []
    )
}

extension WebSocket: NetworkMessageSource {
    func nextMessage(from pipe: NetworkPipe) async throws -> NetworkArrival? {
        let got = try await pipe.receiveMessage()
        let found = contextMetadata(got.context, NWProtocolWebSocket.definition)
        if got.data == nil && found == nil && got.complete { return nil }
        return NetworkArrival(content: got.data ?? Data(), metadata: webSocketMetadata(got))
    }
}

/// A number written with the first byte first in so many bytes.
private func bigEndianBytes(_ number: Int, _ count: Int) -> Data {
    var bytes = Data(count: count)
    for place in 0..<count {
        let shift = (count - 1 - place) * 8
        bytes[place] = shift < Int.bitWidth ? UInt8(truncatingIfNeeded: number >> shift) : 0
    }
    return bytes
}

private func bigEndianNumber(_ bytes: Data) -> Int {
    bytes.reduce(0) { ($0 << 8) | Int($1) }
}

extension TLV: NetworkMessageSource {
    func packed(_ content: Data, type: Int) -> Data {
        bigEndianBytes(type, typeBytes) + bigEndianBytes(content.count, lengthBytes) + content
    }

    func nextMessage(from pipe: NetworkPipe) async throws -> NetworkArrival? {
        let head = typeBytes + lengthBytes
        let type: Int
        let content: Data
        if overStream {
            guard let start = try await pipe.receiveExactly(head) else { return nil }
            type = bigEndianNumber(start.prefix(typeBytes))
            let length = bigEndianNumber(start.suffix(lengthBytes))
            guard let body = try await pipe.receiveExactly(length) else { throw NWError.posix(.ECONNRESET) }
            content = body
        } else {
            let got = try await pipe.receiveMessage()
            guard let whole = got.data else { return nil }
            guard whole.count >= head else { throw NWError.posix(.EBADMSG) }
            type = bigEndianNumber(whole.prefix(typeBytes))
            content = whole.dropFirst(head)
        }
        let metadata = Metadata(type: type, length: content.count, isComplete: true, lastMessage: false, other: [])
        return NetworkArrival(content: content, metadata: metadata)
    }
}

extension Coder: NetworkMessageSource {
    /// The bytes of one value; over a stream, four bytes of length come first.
    func packed(_ value: Sending) throws -> Data {
        let body = try coder.makeEncoder().encode(value)
        return overStream ? bigEndianBytes(body.count, 4) + body : body
    }

    func nextMessage(from pipe: NetworkPipe) async throws -> NetworkArrival? {
        let body: Data
        if overStream {
            guard let length = try await pipe.receiveExactly(4) else { return nil }
            guard let found = try await pipe.receiveExactly(bigEndianNumber(length)) else {
                throw NWError.posix(.ECONNRESET)
            }
            body = found
        } else {
            let got = try await pipe.receiveMessage()
            guard let whole = got.data else { return nil }
            body = whole
        }
        let value = try coder.makeDecoder().decode(Receiving.self, from: body)
        let metadata = Metadata(isComplete: true, lastMessage: false, other: [])
        return NetworkArrival(content: value, metadata: metadata)
    }
}

extension Framer: NetworkMessageSource {
    func nextMessage(from pipe: NetworkPipe) async throws -> NetworkArrival? {
        let got = try await pipe.receiveMessage()
        guard let found = contextMetadata(got.context, T.definition) else {
            if got.data == nil && got.complete { return nil }
            throw NWError.posix(.EBADMSG)
        }
        let metadata = Metadata(
            framer: NWProtocolFramer.Message(found), isComplete: got.complete, lastMessage: false,
            other: got.context?.protocolMetadata
        )
        return NetworkArrival(content: got.data ?? Data(), metadata: metadata)
    }
}

extension NetworkChannel {
    fileprivate func nextTyped<Content, Metadata>() async throws -> (content: Content, metadata: Metadata) {
        guard let source = top as? NetworkMessageSource,
            let next = try await source.nextMessage(from: pipe)
        else { throw NWError.posix(.ENOTCONN) }
        return (content: next.content as! Content, metadata: next.metadata as! Metadata)
    }
}

extension NetworkChannel where ApplicationProtocol: MessageProtocol {
    public var messages: AsyncThrowingStream<
        ApplicationProtocol.Message<ApplicationProtocol.ContentType>, any Error
    > {
        let source = top as? NetworkMessageSource
        let pipe = self.pipe
        return AsyncThrowingStream(unfolding: {
            guard let source = source, let next = try await source.nextMessage(from: pipe) else { return nil }
            return (
                content: next.content as! ApplicationProtocol.ContentType,
                metadata: next.metadata as! ApplicationProtocol.Metadata
            )
        })
    }
}

/// Lets only the first of two answers through.
private final class AnswerOnce: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Void, Error>?

    init(_ continuation: CheckedContinuation<Void, Error>) { self.continuation = continuation }

    func finish(_ error: Error?) {
        lock.lock()
        let waiting = continuation
        continuation = nil
        lock.unlock()
        if let error = error {
            waiting?.resume(throwing: error)
        } else {
            waiting?.resume()
        }
    }
}

extension NetworkChannel where ApplicationProtocol == WebSocket {
    private func context(
        _ metadata: NWProtocolWebSocket.Metadata, _ other: [NWProtocolMetadata], final: Bool = false
    ) -> NWConnection.ContentContext {
        NWConnection.ContentContext(identifier: "webSocket", isFinal: final, metadata: [metadata] + other)
    }

    public func send(
        _ content: String, @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) async throws {
        try await pipe.send(Data(content.utf8), context(.init(opcode: .text), builder()), complete: true)
    }

    public func sendIdempotent(
        _ content: String, @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) {
        pipe.post(Data(content.utf8), context(.init(opcode: .text), builder()), complete: true)
    }

    public func send<Content>(
        _ content: Content, @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) async throws where Content: DataProtocol {
        try await pipe.send(Data(content), context(.init(opcode: .binary), builder()), complete: true)
    }

    public func sendIdempotent<Content>(
        _ content: Content, @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) where Content: DataProtocol {
        pipe.post(Data(content), context(.init(opcode: .binary), builder()), complete: true)
    }

    public func startSend(
        _ content: String, @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] },
        handler: (_ send: (_ content: String, _ isComplete: Bool) async throws -> Void) async throws -> Void
    ) async throws {
        let shared = context(.init(opcode: .text), builder())
        let pipe = self.pipe
        try await pipe.send(Data(content.utf8), shared, complete: false)
        try await handler { part, isComplete in
            try await pipe.send(Data(part.utf8), shared, complete: isComplete)
        }
    }

    public func startSend<Content>(
        _ content: Content, @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] },
        handler: (_ send: (_ content: Content, _ isComplete: Bool) async throws -> Void) async throws -> Void
    ) async throws where Content: DataProtocol {
        let shared = context(.init(opcode: .binary), builder())
        let pipe = self.pipe
        try await pipe.send(Data(content), shared, complete: false)
        try await handler { part, isComplete in
            try await pipe.send(Data(part), shared, complete: isComplete)
        }
    }

    public func ping<Content>(
        _ content: Content? = nil, @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) async throws where Content: DataProtocol {
        let ping = NWProtocolWebSocket.Metadata(opcode: .ping)
        let sending = context(ping, builder())
        let connection = pipe.connection
        pipe.start()
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            let answer = AnswerOnce(continuation)
            ping.setPongHandler(.global()) { error in answer.finish(error) }
            connection.send(
                content: content.map { Data($0) }, contentContext: sending, isComplete: true,
                completion: .contentProcessed { error in
                    if let error = error { answer.finish(error) }
                }
            )
        }
    }

    public func pong<Content>(
        _ content: Content? = nil, @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) async throws where Content: DataProtocol {
        let sending = context(.init(opcode: .pong), builder())
        try await pipe.send(content.map { Data($0) }, sending, complete: true)
    }

    public func close(
        code: NWProtocolWebSocket.CloseCode = .protocolCode(.normalClosure), reason: String? = nil,
        @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) async throws {
        let closing = NWProtocolWebSocket.Metadata(opcode: .close)
        closing.closeCode = code
        let content = reason.map { Data($0.utf8) }
        try await pipe.send(content, context(closing, builder(), final: true), complete: true)
    }

    public func receive() async throws -> ApplicationProtocol.Message<Data> {
        try await nextTyped()
    }

    public func startReceive(
        _ handler: (
            _ receive: (_ atLeast: Int, _ atMost: Int) async throws -> ApplicationProtocol.Message<Data>
        ) async throws -> Void
    ) async throws {
        let pipe = self.pipe
        try await handler { atLeast, atMost in
            let got = try await pipe.receive(atLeast: atLeast, atMost: atMost)
            return (content: got.data ?? Data(), metadata: webSocketMetadata(got))
        }
    }
}

extension NetworkChannel where ApplicationProtocol == TLV {
    public func send<Content>(
        _ content: Content, type: Int, lastMessage: Bool = false,
        @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) async throws where Content: DataProtocol {
        guard let framing = top else { throw NWError.posix(.ENOTCONN) }
        let bytes = framing.packed(Data(content), type: type)
        try await pipe.send(bytes, outgoing(builder(), final: lastMessage), complete: true)
    }

    public func sendIdempotent<Content>(
        _ content: Content, type: Int, lastMessage: Bool = false,
        @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) where Content: DataProtocol {
        guard let framing = top else { return }
        let bytes = framing.packed(Data(content), type: type)
        pipe.post(bytes, outgoing(builder(), final: lastMessage), complete: true)
    }

    public func receive() async throws -> ApplicationProtocol.Message<Data> {
        try await nextTyped()
    }
}

extension NetworkChannel {
    public func send<Sending, Receiving, CoderType>(
        _ content: Sending, @ProtocolMetadataBuilder metadata builder: () -> [NWProtocolMetadata] = { [] }
    ) async throws
    where ApplicationProtocol == Coder<Sending, Receiving, CoderType>, Sending: Encodable, Receiving: Decodable,
        CoderType: NetworkCoder {
        guard let coding = top else { throw NWError.posix(.ENOTCONN) }
        try await pipe.send(try coding.packed(content), outgoing(builder(), final: false), complete: true)
    }

    public func receive<Sending, Receiving, CoderType>() async throws -> ApplicationProtocol.Message<Receiving>
    where ApplicationProtocol == Coder<Sending, Receiving, CoderType>, Sending: Encodable, Receiving: Decodable,
        CoderType: NetworkCoder {
        try await nextTyped()
    }
}

extension NetworkChannel {
    public func send<T>(
        _ content: Data, lastMessage: Bool = false, metadata: NWProtocolFramer.Message? = nil,
        @ProtocolMetadataBuilder other builder: () -> [NWProtocolMetadata] = { [] }
    ) async throws where ApplicationProtocol == Framer<T>, T: FramerProtocol {
        let message = metadata ?? NWProtocolFramer.Message(definition: T.definition)
        let context = NWConnection.ContentContext(
            identifier: "framed", isFinal: lastMessage, metadata: [message] + builder()
        )
        try await pipe.send(content, context, complete: true)
    }

    public func receive<T>() async throws -> ApplicationProtocol.Message<Data>
    where ApplicationProtocol == Framer<T>, T: FramerProtocol {
        try await nextTyped()
    }
}
