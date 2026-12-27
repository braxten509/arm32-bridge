// What later systems added about the route to the network: radio kinds, link quality and more.
//
// Used by games that adapt to the kind of connection the phone has.
// Uses the nw_path, nw_path_monitor and nw_ip calls.
//
// Main parts, in order: radio kinds, paths, the path monitor, IP settings, endpoints and errors.

import Dispatch
import Foundation
@_exported import Network

private let preferenceKey = KeptKey()
private let loopbackKey = KeptKey()

extension NWInterface {
    public enum RadioType: Sendable {
        public enum WiFi: Sendable {
            case b
            case a
            case g
            case n
            case ac
            case ax
        }

        public enum Cellular: Sendable {
            public enum NewRadio5GVariant: Sendable {
                case sub6GHz
                case mmWave
            }

            case lte
            case dualConnectivity5G(NewRadio5GVariant)
            case standalone5G(NewRadio5GVariant)
            case wcdma
            case gsm
            case cdma
            case evdo
        }

        case wifi(WiFi)
        case cell(Cellular)

        init?(number: Int) {
            switch number {
            case 1: self = .wifi(.b)
            case 2: self = .wifi(.a)
            case 3: self = .wifi(.g)
            case 4: self = .wifi(.n)
            case 5: self = .wifi(.ac)
            case 6: self = .wifi(.ax)
            case 0x80: self = .cell(.lte)
            case 0x81: self = .cell(.dualConnectivity5G(.sub6GHz))
            case 0x82: self = .cell(.dualConnectivity5G(.mmWave))
            case 0x83: self = .cell(.standalone5G(.sub6GHz))
            case 0x84: self = .cell(.standalone5G(.mmWave))
            case 0x85: self = .cell(.wcdma)
            case 0x86: self = .cell(.gsm)
            case 0x87: self = .cell(.cdma)
            case 0x88: self = .cell(.evdo)
            default: return nil
            }
        }
    }
}

extension NWPath {
    public enum LinkQuality: Sendable {
        case unknown
        case minimal
        case moderate
        case good
    }

    public var isUltraConstrained: Bool {
        nw.map { nw_path_is_ultra_constrained($0) } ?? false
    }

    public var gateways: [NWEndpoint] {
        guard let path = nw else { return [] }
        var found: [NWEndpoint] = []
        nw_path_enumerate_gateways(path) { endpoint in
            if let gateway = NWEndpoint(endpoint) { found.append(gateway) }
            return true
        }
        return found
    }

    public var linkQuality: LinkQuality {
        guard let path = nw else { return .unknown }
        switch nw_path_get_link_quality(path) {
        case nw_link_quality_minimal: return .minimal
        case nw_link_quality_moderate: return .moderate
        case nw_link_quality_good: return .good
        default: return .unknown
        }
    }
}

extension NWPathMonitor {
    public convenience init(prohibitedInterfaceTypes: [NWInterface.InterfaceType]) {
        self.init()
        if let monitor = privateField("nw", of: self, as: nw_path_monitor_t.self) {
            for type in prohibitedInterfaceTypes {
                nw_path_monitor_prohibit_interface_type(monitor, type.nw)
            }
        }
    }
}

extension NWPathMonitor: @unchecked Sendable {}

extension NWPathMonitor: CustomDebugStringConvertible {
    public final var debugDescription: String { "NWPathMonitor \(currentPath)" }
}

extension NWPathMonitor: AsyncSequence {
    public typealias Element = NWPath

    public struct Iterator: AsyncIteratorProtocol {
        var paths: AsyncStream<NWPath>.Iterator

        public mutating func next() async -> NWPath? {
            await paths.next()
        }
    }

    public final __consuming func makeAsyncIterator() -> Iterator {
        let paths = AsyncStream<NWPath> { continuation in
            pathUpdateHandler = { path in continuation.yield(path) }
            continuation.onTermination = { _ in self.cancel() }
            if queue == nil {
                start(queue: DispatchQueue(label: "NWPathMonitor"))
            }
        }
        return Iterator(paths: paths.makeAsyncIterator())
    }
}

extension NWProtocolIP.Options {
    public enum AddressPreference {
        case `default`
        case temporary
        case stable
    }

    public var localAddressPreference: AddressPreference {
        get { keptValue(self, preferenceKey.pointer, otherwise: .default) }
        set {
            keepValue(self, preferenceKey.pointer, newValue)
            let number: Int
            switch newValue {
            case .default: number = 0
            case .temporary: number = 1
            case .stable: number = 2
            }
            nw_ip_options_set_local_address_preference(nw, networkChoice(number))
        }
    }

    public var disableMulticastLoopback: Bool {
        get { keptValue(self, loopbackKey.pointer, otherwise: false) }
        set {
            keepValue(self, loopbackKey.pointer, newValue)
            nw_ip_options_set_disable_multicast_loopback(nw, newValue)
        }
    }
}

extension NWProtocolIP.Metadata {
    public func ecn(_ ecn: NWProtocolIP.ECN) -> Self {
        self.ecn = ecn
        return self
    }

    public func serviceClass(_ serviceClass: NWParameters.ServiceClass) -> Self {
        self.serviceClass = serviceClass
        return self
    }
}

extension IPv6Address {
    public var isUniqueLocal: Bool {
        rawValue.first == 0xfc || rawValue.first == 0xfd
    }
}

extension NWEndpoint {
    /// The text record announced with a service; an endpoint by itself carries none.
    public var txtRecord: NWTXTRecord? { nil }

    public init?(copying endpoint: NWEndpoint, newPort: NWEndpoint.Port) {
        guard case .hostPort(let host, _) = endpoint else { return nil }
        self = .hostPort(host: host, port: newPort)
    }
}

extension NWError: CustomNSError {
    public var errorCode: Int {
        switch self {
        case .posix(let code): return Int(code.rawValue)
        case .dns(let code): return Int(code)
        case .tls(let status): return Int(status)
        default: return 0
        }
    }

    public var errorUserInfo: [String: Any] {
        [NSLocalizedDescriptionKey: debugDescription]
    }

    public var _domain: String {
        switch self {
        case .posix: return NSPOSIXErrorDomain
        case .dns: return "kNWErrorDomainDNS"
        case .tls: return "kNWErrorDomainTLS"
        default: return "kNWErrorDomain"
        }
    }
}
