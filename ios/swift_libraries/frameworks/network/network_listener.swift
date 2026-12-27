// NetworkListener: accepts connections in the later, awaitable way, and announces itself if asked.
//
// Used by games that host other players.
// Uses NWListener of Swift's Network layer, the protocol stacks and NetworkConnection.
//
// Main parts, in order: what can be announced, the listener, its handlers, running it.

import Dispatch
import Foundation
@_exported import Network

public protocol ListenerProvider {
    var service: NWListener.Service { get }
}

public struct BonjourListenerProvider: ListenerProvider {
    private let announced: NWListener.Service

    public init(name: String? = nil, type: String, domain: String? = nil, txtRecord: NWTXTRecord? = nil) {
        announced = NWListener.Service(name: name, type: type, domain: domain, txtRecord: txtRecord?.data)
    }

    public var service: NWListener.Service { announced }
}

extension ListenerProvider where Self == BonjourListenerProvider {
    public static func bonjour(
        name: String? = nil, type: String, domain: String? = nil, txtRecord: NWTXTRecord? = nil
    ) -> BonjourListenerProvider {
        BonjourListenerProvider(name: name, type: type, domain: domain, txtRecord: txtRecord)
    }
}

public final class NetworkListener<ApplicationProtocol>: @unchecked Sendable, CustomDebugStringConvertible
where ApplicationProtocol: NetworkProtocolOptions {
    public enum State: Equatable, Sendable {
        case setup
        case waiting(NWError)
        case ready
        case failed(NWError)
        case cancelled

        init(_ state: NWListener.State) {
            switch state {
            case .setup: self = .setup
            case .waiting(let error): self = .waiting(error)
            case .ready: self = .ready
            case .failed(let error): self = .failed(error)
            case .cancelled: self = .cancelled
            }
        }
    }

    public enum ServiceRegistrationChange: Sendable {
        case add(NWEndpoint)
        case remove(NWEndpoint)
    }

    public typealias StateUpdateHandler = @isolated(any) @Sendable (
        _ listener: NetworkListener<ApplicationProtocol>, _ state: NetworkListener<ApplicationProtocol>.State
    ) -> Void

    public typealias ServiceRegistrationUpdateHandler = @isolated(any) @Sendable (
        _ listener: NetworkListener<ApplicationProtocol>,
        _ change: NetworkListener<ApplicationProtocol>.ServiceRegistrationChange
    ) -> Void

    private let listener: NWListener
    private let top: ApplicationProtocol
    private let queue = DispatchQueue(label: "NetworkListener")
    private var watchers: [(NWListener.State) -> Void] = []
    private var started = false
    private var current = State.setup

    public var debugDescription: String { "NetworkListener \(current)" }

    public convenience init(
        for provider: (any ListenerProvider)? = nil,
        @ProtocolStackBuilder<ApplicationProtocol> using builder: () -> ApplicationProtocol
    ) throws {
        try self.init(for: provider, using: NWParametersBuilder<ApplicationProtocol>(builder))
    }

    public convenience init(
        for provider: (any ListenerProvider)? = nil, using builder: NWParametersBuilder<ApplicationProtocol>
    ) throws {
        let listener = try NWListener(using: builder.parameters)
        listener.service = provider?.service
        self.init(listener: listener, top: builder.top)
    }

    private init(listener: NWListener, top: ApplicationProtocol) {
        self.listener = listener
        self.top = top
        listener.stateUpdateHandler = { [weak self] state in
            guard let self = self else { return }
            self.current = State(state)
            self.watchers.forEach { $0(state) }
        }
    }

    deinit {
        listener.cancel()
    }

    private func start() {
        queue.sync {
            if started { return }
            started = true
            listener.start(queue: queue)
        }
    }

    private func watch(_ watcher: @escaping (NWListener.State) -> Void) {
        queue.async {
            self.watchers.append(watcher)
            if self.listener.state != .setup { watcher(self.listener.state) }
        }
    }

    @discardableResult
    public final func onStateUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            _ listener: NetworkListener<ApplicationProtocol>, _ state: NetworkListener<ApplicationProtocol>.State
        ) -> Void
    ) -> Self {
        let deliver = orderedDelivery { [weak self] (state: State) in
            if let self = self { await handler(self, state) }
        }
        watch { deliver(State($0)) }
        return self
    }

    @discardableResult
    public final func onServiceRegistrationUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            _ listener: NetworkListener<ApplicationProtocol>,
            _ change: NetworkListener<ApplicationProtocol>.ServiceRegistrationChange
        ) -> Void
    ) -> Self {
        let deliver = orderedDelivery { [weak self] (change: ServiceRegistrationChange) in
            if let self = self { await handler(self, change) }
        }
        listener.serviceRegistrationUpdateHandler = { change in
            switch change {
            case .add(let endpoint): deliver(.add(endpoint))
            case .remove(let endpoint): deliver(.remove(endpoint))
            }
        }
        return self
    }

    public final func newConnectionLimit(_ limit: Int) -> Self {
        listener.newConnectionLimit = limit
        return self
    }

    public final var newConnectionLimit: Int {
        get { listener.newConnectionLimit }
        set { listener.newConnectionLimit = newValue }
    }

    public final var service: NWListener.Service? {
        get { listener.service }
        set { listener.service = newValue }
    }

    public final var port: NWEndpoint.Port? { listener.port }

    /// Takes arrivals until the listener fails or the task is cancelled, serving each in its own task.
    private func accept<Arrival>(
        _ install: (@escaping @Sendable (Arrival) -> Void) -> Void,
        _ serve: @escaping @Sendable (Arrival) async -> Void
    ) async throws {
        let listener = self.listener
        let arrivals = AsyncStream<Arrival> { continuation in
            install { continuation.yield($0) }
            watch { state in
                switch state {
                case .failed, .cancelled: continuation.finish()
                default: break
                }
            }
        }
        start()
        await withTaskCancellationHandler {
            await withTaskGroup(of: Void.self) { tasks in
                for await arrival in arrivals {
                    tasks.addTask { await serve(arrival) }
                }
            }
        } onCancel: {
            listener.cancel()
        }
        if case .failed(let error) = current { throw error }
        try Task.checkCancellation()
    }

    fileprivate func acceptConnections(
        _ handler: @escaping @Sendable (NetworkConnection<ApplicationProtocol>) async throws -> Void
    ) async throws {
        let top = self.top
        let parameters = listener.parameters
        let listener = self.listener
        try await accept({ yield in listener.newConnectionHandler = { yield($0) } }) { (arrival: NWConnection) in
            let pipe = NetworkPipe(arrival)
            pipe.start()
            let connection = NetworkConnection<ApplicationProtocol>(
                pipe: pipe, group: nil, top: top, parameters: parameters
            )
            try? await handler(connection)
        }
    }

    fileprivate func acceptLinks(
        _ handler: @escaping @Sendable (NetworkConnection<ApplicationProtocol>) async throws -> Void
    ) async throws {
        let top = self.top
        let parameters = listener.parameters
        let listener = self.listener
        try await accept({ yield in listener.newConnectionGroupHandler = { yield($0) } }) {
            (arrival: NWConnectionGroup) in
            let link = NetworkConnection<ApplicationProtocol>(
                pipe: nil, group: arrival, top: top, parameters: parameters
            )
            link.startGroup()
            try? await handler(link)
        }
    }
}

extension NetworkListener where ApplicationProtocol: OneToOneProtocol {
    public final func run(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            NetworkConnection<ApplicationProtocol>
        ) async throws -> Void
    ) async throws {
        try await acceptConnections { try await handler($0) }
    }
}

extension NetworkListener where ApplicationProtocol: MultiplexProtocol {
    public final func run(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            NetworkConnection<ApplicationProtocol>
        ) async throws -> Void
    ) async throws {
        try await acceptLinks { try await handler($0) }
    }
}
