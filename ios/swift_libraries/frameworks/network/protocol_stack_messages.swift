// The message layers of a stack: QUIC, WebSocket, a game's own framer, tagged values and coded values.
//
// Used by games that build a NetworkConnection or a NetworkListener.
// Uses the older options classes, and Foundation's coders.
//
// Main parts, in order: QUIC, WebSocket, framer, tagged values, coders, coded values.

import Foundation
import Security
@_exported import Network

public struct QUICDatagram: DatagramProtocol {
    public struct Metadata: NetworkMetadataProtocol {
        public let other: [NWProtocolMetadata]
    }

    public typealias ContentType = Data
    public typealias BelowProtocol = Void
    public typealias LegacyMessage = (content: Data, metadata: [NWProtocolMetadata]?)
    public typealias ProtocolStorage = DefaultProtocolStorage

    init() {}
}

extension QUICDatagram: NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan) {}
}

public struct QUICStream: StreamProtocol {
    public struct Metadata: NetworkMetadataProtocol {
        public let endOfStream: Bool
        public let other: [NWProtocolMetadata]
    }

    public enum Directionality: Equatable, Hashable {
        case unidirectional
        case bidirectional
    }

    public enum Initiator: Equatable, Hashable {
        case client
        case server
    }

    public typealias BelowProtocol = Void
    public typealias ProtocolStorage = DefaultProtocolStorage

    init() {}
}

extension QUICStream: NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan) {}
}

public struct QUIC: MultiplexProtocol {
    public struct Metadata: NetworkMetadataProtocol {}

    public struct ProtocolStorage: ConnectionStorage {
        public init() {}
    }

    public typealias BelowProtocol = UDP

    let alpn: [String]
    private let below: UDP
    private var changes: [(NWProtocolQUIC.Options) -> Void] = []
    var security = NetworkSecuritySettings()

    public init(alpn: [String]) {
        self.alpn = alpn
        below = UDP()
    }

    public init(alpn: [String], @ProtocolStackBuilder<UDP> _ builder: () -> UDP) {
        self.alpn = alpn
        below = builder()
    }

    private func changing(_ change: @escaping (NWProtocolQUIC.Options) -> Void) -> QUIC {
        var copy = self
        copy.changes.append(change)
        return copy
    }

    public func idleTimeout(_ timeout: Int) -> QUIC { changing { $0.idleTimeout = timeout } }

    public func maxUDPPayloadSize(_ size: Int) -> QUIC { changing { $0.maxUDPPayloadSize = size } }

    public func initialMaxData(_ initialMaxData: Int) -> QUIC {
        changing { $0.initialMaxData = initialMaxData }
    }

    public func initialMaxStreamDataBidirectionalRemote(_ initialMaxStreamDataBidiRemote: Int) -> QUIC {
        changing { $0.initialMaxStreamDataBidirectionalRemote = initialMaxStreamDataBidiRemote }
    }

    public func initialMaxStreamDataBidirectionalLocal(_ initialMaxStreamDataBidiLocal: Int) -> QUIC {
        changing { $0.initialMaxStreamDataBidirectionalLocal = initialMaxStreamDataBidiLocal }
    }

    public func initialMaxStreamDataUnidirectional(_ initialMaxStreamDataUni: Int) -> QUIC {
        changing { $0.initialMaxStreamDataUnidirectional = initialMaxStreamDataUni }
    }

    public func initialMaxBidirectionalStreams(_ initialMaxStreamsBidi: Int) -> QUIC {
        changing { $0.initialMaxStreamsBidirectional = initialMaxStreamsBidi }
    }

    public func initialMaxUnidirectionalStreams(_ initialMaxStreamDataUni: Int) -> QUIC {
        changing { $0.initialMaxStreamsUnidirectional = initialMaxStreamDataUni }
    }

    public func maxDatagramFrameSize(_ size: Int) -> QUIC { changing { $0.maxDatagramFrameSize = size } }

    public var tls: QUIC.TLS { QUIC.TLS(quic: self) }

    public struct TLS {
        let quic: QUIC

        private func with(_ security: NetworkSecuritySettings) -> QUIC {
            var copy = quic
            copy.security = security
            return copy
        }

        public func localIdentity(_ identity: sec_identity_t) -> QUIC { with(quic.security.identity(identity)) }

        public func certificateValidator(
            @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
                sec_protocol_metadata_t, sec_trust_t
            ) async -> Bool
        ) -> QUIC {
            with(quic.security.validator(handler))
        }

        public func peerAuthentication(_ preference: Network.TLS.PeerAuthentication) -> QUIC {
            let level: Int
            switch preference {
            case .none: level = 0
            case .optional: level = 1
            case .required: level = 2
            }
            return with(quic.security.peerAuthentication(level))
        }

        public func cipherSuites(_ suites: [tls_ciphersuite_t]) -> QUIC { with(quic.security.cipherSuites(suites)) }

        public func ciphersuiteGroups(_ groups: [tls_ciphersuite_group_t]) -> QUIC {
            with(quic.security.cipherSuiteGroups(groups))
        }
    }
}

extension QUIC: NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan) {
        let options = NWProtocolQUIC.Options(alpn: alpn)
        for change in changes { change(options) }
        security.apply(to: options.securityProtocolOptions)
        plan.transport = options
        // Only the settings below UDP apply; QUIC itself takes UDP's place in the stack.
        var lower = NetworkStackPlan()
        below.install(into: &lower)
        plan.internet += lower.internet
    }
}

public struct WebSocket: MessageProtocol {
    public struct Metadata: NetworkMetadataProtocol {
        public let opcode: NWProtocolWebSocket.Opcode
        public let closeCode: NWProtocolWebSocket.CloseCode?
        public let isComplete: Bool
        public let lastMessage: Bool
        public let other: [NWProtocolMetadata]
    }

    public typealias BelowProtocol = any NetworkProtocolOptions
    public typealias ContentType = Data
    public typealias LegacyMessage = (
        type: NWProtocolWebSocket.Opcode, content: Data, metadata: [NWProtocolMetadata]?, isFinal: Bool
    )
    public typealias ProtocolStorage = DefaultProtocolStorage

    private let below: any NetworkProtocolOptions
    private var changes: [(NWProtocolWebSocket.Options) -> Void] = []

    public init<BelowProtocol>(@ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol)
    where BelowProtocol: StreamProtocol {
        below = builder()
    }

    public init<BelowProtocol>(@ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol)
    where BelowProtocol: MessageProtocol {
        below = builder()
    }

    private func changing(_ change: @escaping (NWProtocolWebSocket.Options) -> Void) -> WebSocket {
        var copy = self
        copy.changes.append(change)
        return copy
    }

    public func additionalHeaders(_ headers: [(name: String, value: String)]) -> WebSocket {
        changing { $0.setAdditionalHeaders(headers) }
    }

    public func subprotocols(_ subprotocols: [String]) -> WebSocket {
        changing { $0.setSubprotocols(subprotocols) }
    }

    public func autoReplyPing(_ reply: Bool) -> WebSocket { changing { $0.autoReplyPing = reply } }

    public func skipHandshake(_ skip: Bool) -> WebSocket { changing { $0.skipHandshake = skip } }

    public func maximumMessageSize(_ size: Int) -> WebSocket { changing { $0.maximumMessageSize = size } }
}

extension WebSocket: NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan) {
        let options = NWProtocolWebSocket.Options()
        for change in changes { change(options) }
        plan.add(application: options)
        (below as? NetworkStackLayer)?.install(into: &plan)
    }
}

public protocol FramerProtocol {
    static var definition: NWProtocolFramer.Definition { get }
}

public struct Framer<T>: MessageProtocol where T: FramerProtocol {
    public struct Metadata: NetworkMetadataProtocol {
        public let framer: NWProtocolFramer.Message
        public let isComplete: Bool
        public let lastMessage: Bool
        public let other: [NWProtocolMetadata]

        public init(
            framer: NWProtocolFramer.Message, isComplete: Bool, lastMessage: Bool, other: [NWProtocolMetadata]?
        ) {
            self.framer = framer
            self.isComplete = isComplete
            self.lastMessage = lastMessage
            self.other = other ?? []
        }
    }

    public typealias ContentType = Data
    public typealias BelowProtocol = any NetworkProtocolOptions
    public typealias LegacyMessage = (Data, Framer<T>.Metadata)
    public typealias ProtocolStorage = DefaultProtocolStorage

    public var options: NWProtocolFramer.Options
    private let below: any NetworkProtocolOptions

    public init<BelowProtocol>(@ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol)
    where BelowProtocol: StreamProtocol {
        options = NWProtocolFramer.Options(definition: T.definition)
        below = builder()
    }

    public init<BelowProtocol>(@ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol)
    where BelowProtocol: MessageProtocol {
        options = NWProtocolFramer.Options(definition: T.definition)
        below = builder()
    }

    public init<BelowProtocol>(
        using framer: T.Type, @ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol
    ) where BelowProtocol: StreamProtocol {
        options = NWProtocolFramer.Options(definition: framer.definition)
        below = builder()
    }

    public init<BelowProtocol>(
        using framer: T.Type, @ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol
    ) where BelowProtocol: MessageProtocol {
        options = NWProtocolFramer.Options(definition: framer.definition)
        below = builder()
    }
}

extension Framer: NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan) {
        plan.add(application: options)
        (below as? NetworkStackLayer)?.install(into: &plan)
    }
}

public struct TLV: MessageProtocol {
    public struct Metadata: NetworkMetadataProtocol {
        public let type: Int
        public let length: Int
        public let isComplete: Bool
        public let lastMessage: Bool
        public let other: [NWProtocolMetadata]
    }

    public typealias BelowProtocol = any NetworkProtocolOptions
    public typealias ContentType = Data
    public typealias LegacyMessage = (type: Int, content: Data, metadata: [NWProtocolMetadata]?, isFinal: Bool)
    public typealias ProtocolStorage = DefaultProtocolStorage

    private let below: any NetworkProtocolOptions
    let typeBytes: Int
    let lengthBytes: Int
    let overStream: Bool

    public init<BelowProtocol>(@ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol)
    where BelowProtocol: StreamProtocol {
        below = builder()
        typeBytes = 4
        lengthBytes = 4
        overStream = true
    }

    public init<BelowProtocol>(@ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol)
    where BelowProtocol: MessageProtocol {
        below = builder()
        typeBytes = 4
        lengthBytes = 4
        overStream = false
    }

    public init<T, L, BelowProtocol>(
        type: T.Type, length: L.Type, @ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol
    ) where T: Sendable, T: UnsignedInteger, L: Sendable, L: UnsignedInteger, BelowProtocol: StreamProtocol {
        below = builder()
        typeBytes = MemoryLayout<T>.size
        lengthBytes = MemoryLayout<L>.size
        overStream = true
    }

    public init<T, L, BelowProtocol>(
        type: T.Type, length: L.Type, @ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol
    ) where T: Sendable, T: UnsignedInteger, L: Sendable, L: UnsignedInteger, BelowProtocol: MessageProtocol {
        below = builder()
        typeBytes = MemoryLayout<T>.size
        lengthBytes = MemoryLayout<L>.size
        overStream = false
    }
}

extension TLV: NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan) { (below as? NetworkStackLayer)?.install(into: &plan) }
}

public protocol NetworkEncoder {
    func encode<T>(_ value: T) throws -> Data where T: Encodable
}

extension JSONEncoder: NetworkEncoder {}

extension PropertyListEncoder: NetworkEncoder {}

public protocol NetworkDecoder {
    func decode<T>(_ type: T.Type, from data: Data) throws -> T where T: Decodable
}

extension JSONDecoder: NetworkDecoder {}

extension PropertyListDecoder: NetworkDecoder {}

public protocol NetworkCoder: Sendable {
    associatedtype Encoder: NetworkEncoder
    associatedtype Decoder: NetworkDecoder

    init()

    func makeEncoder() -> Self.Encoder

    func makeDecoder() -> Self.Decoder
}

extension NetworkCoder where Self == NetworkJSONCoder {
    public static var json: NetworkJSONCoder { NetworkJSONCoder() }
}

extension NetworkCoder where Self == NetworkPropertyListCoder {
    public static var propertyList: NetworkPropertyListCoder { NetworkPropertyListCoder() }
}

public struct NetworkJSONCoder: NetworkCoder {
    public init() {}

    public func makeEncoder() -> JSONEncoder { JSONEncoder() }

    public func makeDecoder() -> JSONDecoder { JSONDecoder() }
}

public struct NetworkPropertyListCoder: NetworkCoder {
    public init() {}

    public func makeEncoder() -> PropertyListEncoder { PropertyListEncoder() }

    public func makeDecoder() -> PropertyListDecoder { PropertyListDecoder() }
}

public struct Coder<Sending, Receiving, CoderType>: MessageProtocol
where Sending: Encodable, Receiving: Decodable, CoderType: NetworkCoder {
    public struct Metadata: NetworkMetadataProtocol {
        public let isComplete: Bool
        public let lastMessage: Bool
        public let other: [NWProtocolMetadata]
    }

    public typealias ContentType = Receiving
    public typealias BelowProtocol = any NetworkProtocolOptions
    public typealias LegacyMessage = (content: Receiving, metadata: [NWProtocolMetadata]?, isFinal: Bool)
    public typealias ProtocolStorage = DefaultProtocolStorage

    let coder: CoderType
    let overStream: Bool
    private let below: any NetworkProtocolOptions

    public init<BelowProtocol>(
        sending: Sending.Type, receiving: Receiving.Type, using: CoderType,
        @ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol
    ) where BelowProtocol: StreamProtocol {
        coder = using
        overStream = true
        below = builder()
    }

    public init<BelowProtocol>(
        sending: Sending.Type, receiving: Receiving.Type, using: CoderType,
        @ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol
    ) where BelowProtocol: DatagramProtocol {
        coder = using
        overStream = false
        below = builder()
    }

    public init<BelowProtocol>(
        receiving: Receiving.Type, sending: Sending.Type, using: CoderType,
        @ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol
    ) where BelowProtocol: StreamProtocol {
        coder = using
        overStream = true
        below = builder()
    }

    public init<BelowProtocol>(
        receiving: Receiving.Type, sending: Sending.Type, using: CoderType,
        @ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol
    ) where BelowProtocol: DatagramProtocol {
        coder = using
        overStream = false
        below = builder()
    }
}

extension Coder where Sending: Decodable, Sending == Receiving {
    public init<BelowProtocol>(
        _ type: Sending.Type, using: CoderType, @ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol
    ) where BelowProtocol: StreamProtocol {
        self.init(sending: type, receiving: type, using: using, builder)
    }

    public init<BelowProtocol>(
        _ type: Sending.Type, using: CoderType, @ProtocolStackBuilder<BelowProtocol> _ builder: () -> BelowProtocol
    ) where BelowProtocol: DatagramProtocol {
        self.init(sending: type, receiving: type, using: using, builder)
    }
}

extension Coder: NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan) { (below as? NetworkStackLayer)?.install(into: &plan) }
}
