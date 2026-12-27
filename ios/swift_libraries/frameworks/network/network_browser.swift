// NetworkBrowser: looks for announced services in the later, awaitable way.
//
// Used by games that find nearby players.
// Uses NWBrowser and NWTXTRecord.
//
// Main parts, in order: what to look for, Bonjour, the browser, reading a text record into a value.

import Dispatch
import Foundation
@_exported import Network

public protocol BrowserProvider: Sendable {
    associatedtype Endpoint: Connectable
}

/// How a provider asks NWBrowser and reads what it found.
protocol NetworkBrowsing {
    var wanted: NWBrowser.Descriptor { get }
    func found(in results: Set<NWBrowser.Result>) -> [Any]
}

public struct Bonjour: BrowserProvider {
    let type: String
    let domain: String?
    let includeTextRecord: Bool

    public struct Endpoint: Equatable, Identifiable, Sendable, Connectable, CustomStringConvertible {
        public let result: NWBrowser.Result
        public let txtRecord: NWTXTRecord
        public let name: String
        public let type: String
        public let domain: String

        public static func == (lhs: Endpoint, rhs: Endpoint) -> Bool { lhs.result == rhs.result }

        public var id: String { "\(name).\(type).\(domain)" }

        public var nwEndpoint: NWEndpoint { result.endpoint }

        public var description: String { id }
    }
}

extension BrowserProvider where Self == Bonjour {
    public static func bonjour(_ type: String, domain: String? = nil, includeTxtRecord: Bool = false) -> Bonjour {
        Bonjour(type: type, domain: domain, includeTextRecord: includeTxtRecord)
    }
}

extension Bonjour: NetworkBrowsing {
    var wanted: NWBrowser.Descriptor {
        includeTextRecord ? .bonjourWithTXTRecord(type: type, domain: domain) : .bonjour(type: type, domain: domain)
    }

    func found(in results: Set<NWBrowser.Result>) -> [Any] {
        results.compactMap { result -> Endpoint? in
            guard case .service(let name, let type, let domain, _) = result.endpoint else { return nil }
            var record = NWTXTRecord()
            if case .bonjour(let announced) = result.metadata { record = announced }
            return Endpoint(result: result, txtRecord: record, name: name, type: type, domain: domain)
        }
    }
}

extension Bonjour.Endpoint: NetworkEndpointSource {
    var networkEndpoint: NWEndpoint { result.endpoint }
}

public final class NetworkBrowser<Provider>: Sendable, CustomDebugStringConvertible
where Provider: BrowserProvider {
    public enum State: Equatable, Sendable {
        case setup
        case ready
        case failed(NWError)
        case cancelled
        case waiting(NWError)

        init(_ state: NWBrowser.State) {
            switch state {
            case .setup: self = .setup
            case .ready: self = .ready
            case .failed(let error): self = .failed(error)
            case .cancelled: self = .cancelled
            case .waiting(let error): self = .waiting(error)
            }
        }
    }

    public typealias StateUpdateHandler = @isolated(any) @Sendable (
        NetworkBrowser<Provider>, NetworkBrowser<Provider>.State
    ) -> Void

    public enum RunResult<T> {
        case finish(T)
        case `continue`
    }

    private let provider: Provider
    private let parameters: NWParameters
    private let handlers = BrowserHandlers()

    public final var debugDescription: String { "NetworkBrowser \(provider)" }

    public init(for provider: Provider, using parameters: NWParameters? = nil) {
        self.provider = provider
        self.parameters = parameters ?? NWParameters()
    }

    @discardableResult
    public final func onStateUpdate(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            NetworkBrowser<Provider>, NetworkBrowser<Provider>.State
        ) -> Void
    ) -> Self {
        let deliver = orderedDelivery { [weak self] (state: State) in
            if let self = self { await handler(self, state) }
        }
        handlers.add { deliver(State($0)) }
        return self
    }

    public final func run(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            [Provider.Endpoint]
        ) async throws -> Void
    ) async throws {
        try await run { (endpoints: [Provider.Endpoint]) -> RunResult<Never> in
            try await handler(endpoints)
            return .continue
        }
    }

    public final func run<Return>(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            [Provider.Endpoint]
        ) async throws -> NetworkBrowser<Provider>.RunResult<Return>
    ) async throws -> Return {
        guard let browsing = provider as? NetworkBrowsing else { throw NWError.posix(.ENOTSUP) }
        let browser = NWBrowser(for: browsing.wanted, using: parameters)
        let handlers = self.handlers
        let changes = AsyncThrowingStream<Set<NWBrowser.Result>, Error> { continuation in
            browser.browseResultsChangedHandler = { results, _ in continuation.yield(results) }
            browser.stateUpdateHandler = { state in
                handlers.report(state)
                switch state {
                case .failed(let error): continuation.finish(throwing: error)
                case .cancelled: continuation.finish()
                default: break
                }
            }
        }
        browser.start(queue: DispatchQueue(label: "NetworkBrowser"))
        defer { browser.cancel() }
        for try await results in changes {
            let endpoints = browsing.found(in: results).compactMap { $0 as? Provider.Endpoint }
            if case .finish(let value) = try await handler(endpoints) { return value }
        }
        throw CancellationError()
    }
}

private final class BrowserHandlers: @unchecked Sendable {
    private let lock = NSLock()
    private var handlers: [(NWBrowser.State) -> Void] = []

    func add(_ handler: @escaping (NWBrowser.State) -> Void) {
        lock.lock()
        defer { lock.unlock() }
        handlers.append(handler)
    }

    func report(_ state: NWBrowser.State) {
        lock.lock()
        let current = handlers
        lock.unlock()
        current.forEach { $0(state) }
    }
}
