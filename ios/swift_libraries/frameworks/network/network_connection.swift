// NetworkConnection, QUIC's streams and datagrams, and the call that runs work over one connection.
//
// Used by games that talk over the network in the later, awaitable way.
// Uses the channel, connection groups and the protocol stacks.
//
// Main parts, in order: the connection, making one, watching it, QUIC, its streams, run and close.

import Dispatch
import Foundation
import Security
@_exported import Network

/// Something a connection can be made to.
public protocol Connectable {}

public struct UnexpectedEndpointType: Error {
    public let endpoint: NWEndpoint

    public init(endpoint: NWEndpoint) { self.endpoint = endpoint }
}

/// The endpoint behind a value a connection can be made to.
protocol NetworkEndpointSource {
    var networkEndpoint: NWEndpoint { get }
}

private func endpoint(of provider: any Connectable) -> NWEndpoint {
    (provider as? NetworkEndpointSource)?.networkEndpoint ?? .hostPort(host: "", port: .any)
}

public final class NetworkConnection<ApplicationProtocol>: NetworkChannel<ApplicationProtocol>, @unchecked Sendable
where ApplicationProtocol: NetworkProtocolOptions {
    /// Set when the connection is a whole QUIC link, which carries streams and no data of its own.
    let group: NWConnectionGroup?
    private let groupQueue = DispatchQueue(label: "NetworkConnection")
    private var groupWatchers: [(NWConnectionGroup.State) -> Void] = []
    private var groupStarted = false
    var datagramChannel: AnyObject?

    init(pipe: NetworkPipe?, group: NWConnectionGroup?, top: ApplicationProtocol?, parameters: NWParameters) {
        self.group = group
        super.init(pipe: pipe, top: top, parameters: parameters)
        group?.stateUpdateHandler = { [weak self] state in
            self?.groupWatchers.forEach { $0(state) }
        }
    }

    deinit {
        group?.cancel()
    }

    override func currentState() -> State {
        guard let group = group else { return super.currentState() }
        switch group.state {
        case .setup: return groupStarted ? .preparing : .setup
        case .waiting(let error): return .waiting(error)
        case .ready: return .ready
        case .failed(let error): return .failed(error)
        case .cancelled: return .cancelled
        }
    }

    func startGroup() {
        groupQueue.sync {
            if groupStarted { return }
            groupStarted = true
            group?.start(queue: groupQueue)
        }
    }

    func watchGroup(_ watcher: @escaping (NWConnectionGroup.State) -> Void) {
        groupQueue.async {
            self.groupWatchers.append(watcher)
            if let state = self.group?.state, state != .setup { watcher(state) }
        }
    }

    public final var currentPath: NWPath? { channelPipe?.connection.currentPath }

    public final var localEndpoint: NWEndpoint? { currentPath?.localEndpoint }

    public final var remoteEndpoint: NWEndpoint? { currentPath?.remoteEndpoint }

    public final func tryNextEndpoint() {
        channelPipe?.connection.cancelCurrentEndpoint()
    }

    func close() {
        channelPipe?.connection.cancel()
        group?.cancel()
    }

    @discardableResult
    public final func onStateUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            _ connection: NetworkConnection<ApplicationProtocol>, _ state: NetworkChannel<ApplicationProtocol>.State
        ) -> Void
    ) -> Self {
        let deliver = orderedDelivery { [weak self] (state: NetworkChannel<ApplicationProtocol>.State) in
            if let self = self { await handler(self, state) }
        }
        if group == nil {
            pipe.watch { deliver(State($0)) }
        } else {
            watchGroup { [weak self] _ in
                if let self = self { deliver(self.state) }
            }
        }
        return self
    }

    fileprivate func watchPath(_ install: (NWConnection) -> Void) -> Self {
        if let pipe = channelPipe {
            install(pipe.connection)
            pipe.start()
        }
        return self
    }
}

extension NetworkConnection where ApplicationProtocol: OneToOneProtocol {
    public convenience init(
        to endpoint: NWEndpoint,
        @ProtocolStackBuilder<ApplicationProtocol> using builder: () -> ApplicationProtocol
    ) {
        self.init(to: endpoint, using: NWParametersBuilder<ApplicationProtocol>(builder))
    }

    public convenience init(
        to provider: any Connectable,
        @ProtocolStackBuilder<ApplicationProtocol> using builder: () -> ApplicationProtocol
    ) {
        self.init(to: endpoint(of: provider), using: NWParametersBuilder<ApplicationProtocol>(builder))
    }

    public convenience init(to endpoint: NWEndpoint, using builder: NWParametersBuilder<ApplicationProtocol>) {
        let connection = NWConnection(to: endpoint, using: builder.parameters)
        self.init(pipe: NetworkPipe(connection), group: nil, top: builder.top, parameters: builder.parameters)
    }

    public convenience init(to provider: any Connectable, using builder: NWParametersBuilder<ApplicationProtocol>) {
        self.init(to: endpoint(of: provider), using: builder)
    }

    @discardableResult
    public final func onPathUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            _ connection: NetworkConnection<ApplicationProtocol>, _ newPath: NWPath
        ) -> Void
    ) -> Self {
        let deliver = orderedDelivery { [weak self] (path: NWPath) in
            if let self = self { await handler(self, path) }
        }
        return watchPath { $0.pathUpdateHandler = { deliver($0) } }
    }

    @discardableResult
    public final func onViabilityUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            _ connection: NetworkConnection<ApplicationProtocol>, _ newViable: Bool
        ) -> Void
    ) -> Self {
        let deliver = orderedDelivery { [weak self] (viable: Bool) in
            if let self = self { await handler(self, viable) }
        }
        return watchPath { $0.viabilityUpdateHandler = { deliver($0) } }
    }

    @discardableResult
    public final func onBetterPathUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            _ connection: NetworkConnection<ApplicationProtocol>, _ newValue: Bool
        ) -> Void
    ) -> Self {
        let deliver = orderedDelivery { [weak self] (better: Bool) in
            if let self = self { await handler(self, better) }
        }
        return watchPath { $0.betterPathUpdateHandler = { deliver($0) } }
    }
}

extension NetworkConnection where ApplicationProtocol: MultiplexProtocol {
    public convenience init(
        to endpoint: NWEndpoint,
        @ProtocolStackBuilder<ApplicationProtocol> using builder: () -> ApplicationProtocol
    ) {
        self.init(to: endpoint, using: NWParametersBuilder<ApplicationProtocol>(builder))
    }

    public convenience init(
        to provider: any Connectable,
        @ProtocolStackBuilder<ApplicationProtocol> using builder: () -> ApplicationProtocol
    ) {
        self.init(to: endpoint(of: provider), using: NWParametersBuilder<ApplicationProtocol>(builder))
    }

    public convenience init(to endpoint: NWEndpoint, using builder: NWParametersBuilder<ApplicationProtocol>) {
        let group = NWConnectionGroup(with: NWMultiplexGroup(to: endpoint), using: builder.parameters)
        self.init(pipe: nil, group: group, top: builder.top, parameters: builder.parameters)
    }

    public convenience init(to provider: any Connectable, using builder: NWParametersBuilder<ApplicationProtocol>) {
        self.init(to: endpoint(of: provider), using: builder)
    }

    public final func start() -> Self {
        startGroup()
        return self
    }

    // A whole link has no path of its own to report; the handlers are kept for its streams.
    @discardableResult
    public final func onPathUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            _ connection: NetworkConnection<ApplicationProtocol>, _ newPath: NWPath
        ) -> Void
    ) -> Self {
        self
    }

    @discardableResult
    public final func onViabilityUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            _ connection: NetworkConnection<ApplicationProtocol>, _ newViable: Bool
        ) -> Void
    ) -> Self {
        let deliver = orderedDelivery { [weak self] (viable: Bool) in
            if let self = self { await handler(self, viable) }
        }
        watchGroup { state in deliver(state == .ready) }
        return self
    }

    @discardableResult
    public final func onBetterPathUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            _ connection: NetworkConnection<ApplicationProtocol>, _ newValue: Bool
        ) -> Void
    ) -> Self {
        self
    }
}

extension QUIC {
    public final class Stream<ApplicationProtocol>: NetworkChannel<ApplicationProtocol>, @unchecked Sendable
    where ApplicationProtocol: NetworkProtocolOptions {
        public final let parent: NetworkConnection<QUIC>
        private let opened: QUICStream.Initiator
        private let way: QUICStream.Directionality

        init(
            pipe: NetworkPipe, top: ApplicationProtocol?, parent: NetworkConnection<QUIC>,
            initiator: QUICStream.Initiator, directionality: QUICStream.Directionality
        ) {
            self.parent = parent
            opened = initiator
            way = directionality
            super.init(pipe: pipe, top: top, parameters: parent.parameters)
        }

        private var quicMetadata: NWProtocolQUIC.Metadata? {
            metadata(definition: NWProtocolQUIC.definition) as? NWProtocolQUIC.Metadata
        }

        public final var streamID: UInt64 { quicMetadata?.streamIdentifier ?? 0 }

        public final var directionality: QUICStream.Directionality { way }

        public final var initiator: QUICStream.Initiator { opened }

        public final var streamApplicationErrorCode: UInt64 {
            get { quicMetadata?.streamApplicationErrorCode ?? 0 }
            set { quicMetadata?.streamApplicationErrorCode = newValue }
        }
    }

    public final class Datagrams<ApplicationProtocol>: NetworkChannel<ApplicationProtocol>, @unchecked Sendable
    where ApplicationProtocol: NetworkProtocolOptions {
        public final let parent: NetworkConnection<QUIC>

        init(pipe: NetworkPipe, top: ApplicationProtocol?, parent: NetworkConnection<QUIC>) {
            self.parent = parent
            super.init(pipe: pipe, top: top, parameters: parent.parameters)
        }
    }
}

extension NetworkConnection where ApplicationProtocol == QUIC {
    private var link: NWProtocolQUIC.Metadata? {
        group?.metadata(definition: NWProtocolQUIC.definition) as? NWProtocolQUIC.Metadata
    }

    public final var securityProtocolMetadata: sec_protocol_metadata_t {
        // Only a link that is up has security details to show.
        link!.securityProtocolMetadata
    }

    public final var negotiatedALPN: String? { link?.negotiatedALPN }

    public final var remoteIdleTimeout: Int { link?.remoteIdleTimeout ?? 0 }

    public final var applicationError: NWProtocolQUIC.ApplicationError {
        get { link?.applicationError ?? NWProtocolQUIC.ApplicationError(code: 0) }
        set { link?.applicationError = newValue }
    }

    public final var remoteMaxStreamsUnidirectional: Int { link?.remoteMaxStreamsUnidirectional ?? 0 }

    public final var remoteMaxStreamsBidirectional: Int { link?.remoteMaxStreamsBidirectional ?? 0 }

    public final var usableDatagramFrameSize: Int { link?.usableDatagramFrameSize ?? 0 }

    public final var keepalive: NWProtocolQUIC.Metadata.KeepAliveBehavior {
        get { link?.keepAlive ?? .off }
        set { link?.keepAlive = newValue }
    }

    private func becomeReady() async throws {
        startGroup()
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            var answered = false
            watchGroup { state in
                if answered { return }
                switch state {
                case .ready:
                    answered = true
                    continuation.resume()
                case .failed(let error):
                    answered = true
                    continuation.resume(throwing: error)
                case .cancelled:
                    answered = true
                    continuation.resume(throwing: NWError.posix(.ECANCELED))
                default:
                    break
                }
            }
        }
    }

    private func opened<New>(
        _ top: New, directionality: QUICStream.Directionality
    ) async throws -> QUIC.Stream<New> where New: NetworkProtocolOptions {
        try await becomeReady()
        let options = NWProtocolQUIC.Options()
        options.direction = directionality == .unidirectional ? .unidirectional : .bidirectional
        guard let group = group, let connection = NWConnection(from: group, to: nil, using: options) else {
            throw NWError.posix(.ENOTCONN)
        }
        let pipe = NetworkPipe(connection)
        pipe.start()
        return QUIC.Stream<New>(
            pipe: pipe, top: top, parent: self, initiator: .client, directionality: directionality
        )
    }

    public final func openStream(
        directionality: QUICStream.Directionality = .bidirectional
    ) async throws -> QUIC.Stream<QUICStream> {
        try await opened(QUICStream(), directionality: directionality)
    }

    public final func openStream<NewApplicationProtocol>(
        directionality: QUICStream.Directionality = .bidirectional,
        @ProtocolStackBuilder<NewApplicationProtocol> _ prepending: (QUICStream) -> NewApplicationProtocol
    ) async throws -> QUIC.Stream<NewApplicationProtocol> where NewApplicationProtocol: OneToOneProtocol {
        try await opened(prepending(QUICStream()), directionality: directionality)
    }

    public final var datagrams: QUIC.Datagrams<QUICDatagram> {
        get async throws {
            if let made = datagramChannel as? QUIC.Datagrams<QUICDatagram> { return made }
            try await becomeReady()
            let options = NWProtocolQUIC.Options()
            options.isDatagram = true
            guard let group = group, let connection = NWConnection(from: group, to: nil, using: options) else {
                throw NWError.posix(.ENOTCONN)
            }
            let pipe = NetworkPipe(connection)
            pipe.start()
            let made = QUIC.Datagrams<QUICDatagram>(pipe: pipe, top: QUICDatagram(), parent: self)
            datagramChannel = made
            return made
        }
    }

    /// The connections the other side opens, until the link ends.
    private func arriving() -> AsyncStream<NWConnection> {
        let found = AsyncStream<NWConnection> { continuation in
            group?.newConnectionHandler = { continuation.yield($0) }
            watchGroup { state in
                switch state {
                case .failed, .cancelled: continuation.finish()
                default: break
                }
            }
        }
        startGroup()
        return found
    }

    private func serve<New>(
        _ top: @escaping () -> New,
        _ handler: @escaping @Sendable (QUIC.Stream<New>) async throws -> Void
    ) async throws where New: NetworkProtocolOptions {
        let connections = arriving()
        await withTaskGroup(of: Void.self) { tasks in
            for await connection in connections {
                let pipe = NetworkPipe(connection)
                pipe.start()
                let stream = QUIC.Stream<New>(
                    pipe: pipe, top: top(), parent: self, initiator: .server, directionality: .bidirectional
                )
                tasks.addTask { try? await handler(stream) }
            }
        }
        if case .failed(let error) = state { throw error }
        try Task.checkCancellation()
    }

    public final func inboundStreams(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            QUIC.Stream<QUICStream>
        ) async throws -> Void
    ) async throws {
        try await serve({ QUICStream() }) { try await handler($0) }
    }

    public final func inboundStreams<NewApplicationProtocol>(
        @ProtocolStackBuilder<NewApplicationProtocol> prepending:
            @escaping (QUICStream) -> NewApplicationProtocol,
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            QUIC.Stream<NewApplicationProtocol>
        ) async throws -> Void
    ) async throws where NewApplicationProtocol: OneToOneProtocol {
        try await serve({ prepending(QUICStream()) }) { try await handler($0) }
    }
}

public nonisolated(nonsending) func withNetworkConnection<ApplicationProtocol>(
    to endpoint: NWEndpoint,
    @ProtocolStackBuilder<ApplicationProtocol> using builder: () -> ApplicationProtocol,
    _ handler: (NetworkConnection<ApplicationProtocol>) async throws -> Void
) async throws where ApplicationProtocol: OneToOneProtocol {
    let connection = NetworkConnection<ApplicationProtocol>(to: endpoint, using: builder)
    defer { connection.close() }
    try await handler(connection)
}

public nonisolated(nonsending) func withNetworkConnection<ApplicationProtocol>(
    to endpoint: NWEndpoint, using builder: NWParametersBuilder<ApplicationProtocol>,
    _ handler: (NetworkConnection<ApplicationProtocol>) async throws -> Void
) async throws where ApplicationProtocol: OneToOneProtocol {
    let connection = NetworkConnection<ApplicationProtocol>(to: endpoint, using: builder)
    defer { connection.close() }
    try await handler(connection)
}

public nonisolated(nonsending) func withNetworkConnection<ApplicationProtocol>(
    to endpoint: NWEndpoint,
    @ProtocolStackBuilder<ApplicationProtocol> using builder: () -> ApplicationProtocol,
    _ handler: (NetworkConnection<ApplicationProtocol>) async throws -> Void
) async throws where ApplicationProtocol: MultiplexProtocol {
    let connection = NetworkConnection<ApplicationProtocol>(to: endpoint, using: builder).start()
    defer { connection.close() }
    try await handler(connection)
}

public nonisolated(nonsending) func withNetworkConnection<ApplicationProtocol>(
    to endpoint: NWEndpoint, using builder: NWParametersBuilder<ApplicationProtocol>,
    _ handler: (NetworkConnection<ApplicationProtocol>) async throws -> Void
) async throws where ApplicationProtocol: MultiplexProtocol {
    let connection = NetworkConnection<ApplicationProtocol>(to: endpoint, using: builder).start()
    defer { connection.close() }
    try await handler(connection)
}
