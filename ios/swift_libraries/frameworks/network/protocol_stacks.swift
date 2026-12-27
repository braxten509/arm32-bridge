// The later way to describe a connection: protocols stacked like blocks, each with its own settings.
//
// Used by games that build a NetworkConnection or a NetworkListener.
// Uses the older options classes of Swift's Network layer.
//
// Main parts, in order: what every protocol is, the stack builder, the plan, IP, TCP, UDP, TLS, DTLS.

import Dispatch
import Foundation
import Security
@_exported import Network

public protocol NetworkMetadataProtocol {}

public protocol ConnectionStorage {
    init()
}

public struct DefaultProtocolStorage: ConnectionStorage, Sendable {
    public init() {}
}

public protocol NetworkProtocolOptions {
    associatedtype BelowProtocol
    associatedtype ProtocolStorage: ConnectionStorage = DefaultProtocolStorage
    associatedtype Metadata: NetworkMetadataProtocol

    typealias Message<T> = (content: T, metadata: Self.Metadata)
}

public protocol OneToOneProtocol: NetworkProtocolOptions {}

public protocol MultiplexProtocol: NetworkProtocolOptions {}

public protocol StreamProtocol: OneToOneProtocol {}

public protocol MessageProtocol: OneToOneProtocol {
    associatedtype ContentType
    associatedtype LegacyMessage
}

public protocol DatagramProtocol: MessageProtocol {}

@resultBuilder
public struct ProtocolStackBuilder<ApplicationProtocol, each P>
where ApplicationProtocol: NetworkProtocolOptions, repeat each P: NetworkProtocolOptions {
    public static func buildBlock(
        _ applicationProtocol: ApplicationProtocol, _ belowProtocols: repeat each P
    ) -> (ApplicationProtocol, repeat each P) {
        (applicationProtocol, repeat each belowProtocols)
    }
}

@resultBuilder
public struct ProtocolMetadataBuilder {
    public static func buildBlock(_ metadata: NWProtocolMetadata...) -> [NWProtocolMetadata] {
        metadata
    }
}

/// What one layer of a stack adds to a connection's settings.
protocol NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan)
}

/// The settings gathered from all the layers, top first.
struct NetworkStackPlan {
    var applications: [NWProtocolOptions] = []
    var transport: NWProtocolOptions?
    var internet: [(NWProtocolIP.Options) -> Void] = []

    mutating func add(application: NWProtocolOptions) {
        // A layer listed by itself replaces the one its upper layer brought along.
        applications.removeAll { type(of: $0) == type(of: application) }
        applications.append(application)
    }

    mutating func install(_ stack: Any) {
        if let layer = stack as? NetworkStackLayer {
            layer.install(into: &self)
            return
        }
        for child in Mirror(reflecting: stack).children {
            (child.value as? NetworkStackLayer)?.install(into: &self)
        }
    }

    func apply(to parameters: NWParameters) {
        let stack = parameters.defaultProtocolStack
        if let transport = transport { stack.transportProtocol = transport }
        if !applications.isEmpty { stack.applicationProtocols = applications }
        if let options = stack.internetProtocol as? NWProtocolIP.Options {
            for change in internet { change(options) }
        }
    }
}

public struct IP: NetworkProtocolOptions {
    public struct Metadata: NetworkMetadataProtocol {
        public let other: [NWProtocolMetadata]
    }

    public typealias BelowProtocol = Void
    public typealias ProtocolStorage = DefaultProtocolStorage

    private var changes: [(NWProtocolIP.Options) -> Void] = []

    public init() {}

    private func changing(_ change: @escaping (NWProtocolIP.Options) -> Void) -> IP {
        var copy = self
        copy.changes.append(change)
        return copy
    }

    public func version(_ version: NWProtocolIP.Options.Version) -> IP { changing { $0.version = version } }

    public func hopLimit(_ limit: UInt8) -> IP { changing { $0.hopLimit = limit } }

    public func minimumMTU(_ useMinimumMTU: Bool) -> IP { changing { $0.useMinimumMTU = useMinimumMTU } }

    public func fragmentationDisabled(_ dontFragment: Bool) -> IP {
        changing { $0.disableFragmentation = dontFragment }
    }

    public func receiveTimeCalculated(_ calculateReceiveTime: Bool) -> IP {
        changing { $0.shouldCalculateReceiveTime = calculateReceiveTime }
    }

    public func localAddressPreference(_ preference: NWProtocolIP.Options.AddressPreference) -> IP {
        changing { $0.localAddressPreference = preference }
    }

    public func multicastLoopbackDisabled(_ disableMulticastLoopback: Bool) -> IP {
        changing { $0.disableMulticastLoopback = disableMulticastLoopback }
    }
}

extension IP: NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan) { plan.internet += changes }
}

public struct TCP: StreamProtocol {
    public struct Metadata: NetworkMetadataProtocol {
        public let endOfStream: Bool
        public let other: [NWProtocolMetadata]
    }

    public typealias BelowProtocol = IP
    public typealias ProtocolStorage = DefaultProtocolStorage

    private let below: IP
    private var changes: [(NWProtocolTCP.Options) -> Void] = []

    public init() { below = IP() }

    public init(@ProtocolStackBuilder<IP> _ builder: () -> IP) { below = builder() }

    private func changing(_ change: @escaping (NWProtocolTCP.Options) -> Void) -> TCP {
        var copy = self
        copy.changes.append(change)
        return copy
    }

    public func noDelay(_ noDelay: Bool) -> TCP { changing { $0.noDelay = noDelay } }

    public func noPush(_ noPush: Bool) -> TCP { changing { $0.noPush = noPush } }

    public func noOptions(_ noOptions: Bool) -> TCP { changing { $0.noOptions = noOptions } }

    public func keepalive(idleTimeInSeconds: UInt32, count: UInt32, intervalInSeconds: UInt32) -> TCP {
        changing { options in
            options.enableKeepalive = true
            options.keepaliveIdle = Int(idleTimeInSeconds)
            options.keepaliveCount = Int(count)
            options.keepaliveInterval = Int(intervalInSeconds)
        }
    }

    public func maximumSegmentSize(_ bytes: UInt32) -> TCP { changing { $0.maximumSegmentSize = Int(bytes) } }

    public func connectionTimeout(_ timeout: UInt32) -> TCP { changing { $0.connectionTimeout = Int(timeout) } }

    public func persistTimeout(_ timeout: UInt32) -> TCP { changing { $0.persistTimeout = Int(timeout) } }

    public func retransmitConnectionDropTime(_ timeout: UInt32) -> TCP {
        changing { $0.connectionDropTime = Int(timeout) }
    }

    public func retransmitFinDrop(_ drop: Bool) -> TCP { changing { $0.retransmitFinDrop = drop } }

    public func ackStretchingDisabled(_ disableAckStretching: Bool) -> TCP {
        changing { $0.disableAckStretching = disableAckStretching }
    }

    public func ecnDisabled(_ disableECN: Bool) -> TCP { changing { $0.disableECN = disableECN } }

    public func fastOpenAllowed(_ allowed: Bool) -> TCP { changing { $0.enableFastOpen = allowed } }
}

extension TCP: NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan) {
        let options = NWProtocolTCP.Options()
        for change in changes { change(options) }
        plan.transport = options
        below.install(into: &plan)
    }
}

public struct UDP: DatagramProtocol {
    public struct Metadata: NetworkMetadataProtocol {
        public let other: [NWProtocolMetadata]
    }

    public typealias ContentType = Data
    public typealias BelowProtocol = IP
    public typealias LegacyMessage = (content: Data, metadata: [NWProtocolMetadata]?)
    public typealias ProtocolStorage = DefaultProtocolStorage

    let below: IP
    private var noChecksum = false

    public init() { below = IP() }

    public init(@ProtocolStackBuilder<IP> _ builder: () -> IP) { below = builder() }

    public func noChecksumPreferred(_ noChecksum: Bool) -> UDP {
        var copy = self
        copy.noChecksum = noChecksum
        return copy
    }
}

extension UDP: NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan) {
        let options = NWProtocolUDP.Options()
        if noChecksum { options.preferNoChecksum = true }
        plan.transport = options
        below.install(into: &plan)
    }
}

/// A check of the other side's certificate that may take its time.
typealias NetworkCertificateCheck = @isolated(any) @Sendable (sec_protocol_metadata_t, sec_trust_t) async -> Bool

/// Settings shared by the secure layers, both of TLS and of its datagram form.
struct NetworkSecuritySettings {
    private var changes: [(sec_protocol_options_t) -> Void] = []

    func changing(_ change: @escaping (sec_protocol_options_t) -> Void) -> NetworkSecuritySettings {
        var copy = self
        copy.changes.append(change)
        return copy
    }

    func apply(to security: sec_protocol_options_t) {
        for change in changes { change(security) }
    }

    func options() -> NWProtocolTLS.Options {
        let options = NWProtocolTLS.Options()
        apply(to: options.securityProtocolOptions)
        return options
    }

    func identity(_ identity: sec_identity_t) -> NetworkSecuritySettings {
        changing { sec_protocol_options_set_local_identity($0, identity) }
    }

    func validator(_ handler: @escaping NetworkCertificateCheck) -> NetworkSecuritySettings {
        changing { security in
            let queue = DispatchQueue(label: "NetworkCertificateCheck")
            sec_protocol_options_set_verify_block(security, { metadata, trust, complete in
                Task { complete(await handler(metadata, trust)) }
            }, queue)
        }
    }

    /// Zero asks for no certificate, one takes it if offered, two insists.
    func peerAuthentication(_ level: Int) -> NetworkSecuritySettings {
        changing { security in
            sec_protocol_options_set_peer_authentication_required(security, level == 2)
            if level == 1 {
                typealias Setter = @convention(c) (AnyObject, Bool) -> Void
                let name = "sec_protocol_options_set_peer_authentication_optional"
                networkFunction(name, as: Setter.self)?(security as AnyObject, true)
            }
        }
    }

    func applicationProtocols(_ protocols: [String]) -> NetworkSecuritySettings {
        changing { security in
            for name in protocols { sec_protocol_options_add_tls_application_protocol(security, name) }
        }
    }

    func cipherSuites(_ suites: [tls_ciphersuite_t]) -> NetworkSecuritySettings {
        changing { security in
            for suite in suites { sec_protocol_options_append_tls_ciphersuite(security, suite) }
        }
    }

    func cipherSuiteGroups(_ groups: [tls_ciphersuite_group_t]) -> NetworkSecuritySettings {
        changing { security in
            for group in groups { sec_protocol_options_append_tls_ciphersuite_group(security, group) }
        }
    }

    func earlyData(_ enabled: Bool) -> NetworkSecuritySettings {
        // Early data rides on a resumed session.
        changing { sec_protocol_options_set_tls_resumption_enabled($0, enabled) }
    }

    func tickets(_ enabled: Bool) -> NetworkSecuritySettings {
        changing { sec_protocol_options_set_tls_tickets_enabled($0, enabled) }
    }

    func version(min: tls_protocol_version_t?, max: tls_protocol_version_t?) -> NetworkSecuritySettings {
        changing { security in
            if let lowest = min { sec_protocol_options_set_min_tls_protocol_version(security, lowest) }
            if let highest = max { sec_protocol_options_set_max_tls_protocol_version(security, highest) }
        }
    }
}

public struct TLS: StreamProtocol {
    public struct Metadata: NetworkMetadataProtocol {
        public let endOfStream: Bool
        public let other: [NWProtocolMetadata]
    }

    public typealias BelowProtocol = TCP
    public typealias ProtocolStorage = DefaultProtocolStorage

    private let below: TCP
    private var security = NetworkSecuritySettings()

    public init() { below = TCP() }

    public init(@ProtocolStackBuilder<TCP> _ builder: () -> TCP) { below = builder() }

    private func with(_ security: NetworkSecuritySettings) -> TLS {
        var copy = self
        copy.security = security
        return copy
    }

    public func localIdentity(_ identity: sec_identity_t) -> TLS { with(security.identity(identity)) }

    public func certificateValidator(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            sec_protocol_metadata_t, sec_trust_t
        ) async -> Bool
    ) -> TLS {
        with(security.validator(handler))
    }

    public enum PeerAuthentication {
        case none
        case optional
        case required
    }

    public func peerAuthentication(_ preference: PeerAuthentication) -> TLS {
        let level: Int
        switch preference {
        case .none: level = 0
        case .optional: level = 1
        case .required: level = 2
        }
        return with(security.peerAuthentication(level))
    }

    public func applicationProtocols(_ protocols: [String]) -> TLS {
        with(security.applicationProtocols(protocols))
    }

    public func cipherSuites(_ suites: [tls_ciphersuite_t]) -> TLS { with(security.cipherSuites(suites)) }

    public func cipherSuiteGroups(_ groups: [tls_ciphersuite_group_t]) -> TLS {
        with(security.cipherSuiteGroups(groups))
    }

    public func earlyDataEnabled(_ enabled: Bool) -> TLS { with(security.earlyData(enabled)) }

    public func ticketsEnabled(_ enabled: Bool) -> TLS { with(security.tickets(enabled)) }

    public func version(min: tls_protocol_version_t? = nil, max: tls_protocol_version_t? = nil) -> TLS {
        with(security.version(min: min, max: max))
    }
}

extension TLS: NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan) {
        plan.add(application: security.options())
        below.install(into: &plan)
    }
}

public struct DTLS: DatagramProtocol {
    public struct Metadata: NetworkMetadataProtocol {
        public let other: [NWProtocolMetadata]
    }

    public typealias BelowProtocol = UDP
    public typealias ContentType = Data
    public typealias LegacyMessage = (content: Data, metadata: [NWProtocolMetadata]?)
    public typealias ProtocolStorage = DefaultProtocolStorage

    private let below: UDP
    private var security = NetworkSecuritySettings()

    public init() { below = UDP() }

    public init(@ProtocolStackBuilder<UDP> _ builder: () -> UDP) { below = builder() }

    private func with(_ security: NetworkSecuritySettings) -> DTLS {
        var copy = self
        copy.security = security
        return copy
    }

    public func localIdentity(_ identity: sec_identity_t) -> DTLS { with(security.identity(identity)) }

    public func certificateValidator(
        @_inheritActorContext _ handler: @escaping @isolated(any) @Sendable (
            sec_protocol_metadata_t, sec_trust_t
        ) async -> Bool
    ) -> DTLS {
        with(security.validator(handler))
    }

    public enum PeerAuthentication {
        case none
        case optional
        case required
    }

    public func peerAuthentication(_ preference: PeerAuthentication) -> DTLS {
        let level: Int
        switch preference {
        case .none: level = 0
        case .optional: level = 1
        case .required: level = 2
        }
        return with(security.peerAuthentication(level))
    }

    public func applicationProtocols(_ protocols: [String]) -> DTLS {
        with(security.applicationProtocols(protocols))
    }

    public func cipherSuites(_ suites: [tls_ciphersuite_t]) -> DTLS { with(security.cipherSuites(suites)) }

    public func cipherSuiteGroups(_ groups: [tls_ciphersuite_group_t]) -> DTLS {
        with(security.cipherSuiteGroups(groups))
    }

    public func earlyDataEnabled(_ enabled: Bool) -> DTLS { with(security.earlyData(enabled)) }

    public func ticketsEnabled(_ enabled: Bool) -> DTLS { with(security.tickets(enabled)) }

    public func version(min: tls_protocol_version_t? = nil, max: tls_protocol_version_t? = nil) -> DTLS {
        with(security.version(min: min, max: max))
    }
}

extension DTLS: NetworkStackLayer {
    func install(into plan: inout NetworkStackPlan) {
        plan.add(application: security.options())
        below.install(into: &plan)
    }
}
