// Proxies, and the privacy context that says how names are looked up and which proxies are used.
//
// Used by games that route their traffic through a proxy or ask for encrypted name lookups.
// Uses the nw_proxy_config, nw_relay_hop, nw_resolver_config and nw_privacy_context calls.
//
// Main parts, in order: proxy settings, relay hops, the privacy context, web sessions.

import Foundation
@_exported import Network

private let proxyKey = KeptKey()

public struct ProxyConfiguration: CustomDebugStringConvertible, @unchecked Sendable {
    private let kitObject: nw_proxy_config_t

    public var debugDescription: String { "ProxyConfiguration \(kitObject)" }

    public init(_nw: nw_proxy_config_t) { kitObject = _nw }

    public var _nw: nw_proxy_config_t { kitObject }

    public var allowFailover: Bool {
        get { nw_proxy_config_get_failover_allowed(kitObject) }
        set { nw_proxy_config_set_failover_allowed(kitObject, newValue) }
    }

    public var matchDomains: [String] {
        get {
            var domains: [String] = []
            nw_proxy_config_enumerate_match_domains(kitObject) { domains.append(String(cString: $0)) }
            return domains
        }
        set {
            nw_proxy_config_clear_match_domains(kitObject)
            for domain in newValue { nw_proxy_config_add_match_domain(kitObject, domain) }
        }
    }

    public var excludedDomains: [String] {
        get {
            var domains: [String] = []
            nw_proxy_config_enumerate_excluded_domains(kitObject) { domains.append(String(cString: $0)) }
            return domains
        }
        set {
            nw_proxy_config_clear_excluded_domains(kitObject)
            for domain in newValue { nw_proxy_config_add_excluded_domain(kitObject, domain) }
        }
    }

    public func applyCredential(username: String, password: String) {
        nw_proxy_config_set_username_and_password(kitObject, username, password)
    }

    public init(socksv5Proxy: NWEndpoint) {
        kitObject = nw_proxy_config_create_socksv5(socksv5Proxy.nw!)
    }

    public init(httpCONNECTProxy: NWEndpoint, tlsOptions: NWProtocolTLS.Options? = nil) {
        kitObject = nw_proxy_config_create_http_connect(httpCONNECTProxy.nw!, tlsOptions?.nw)
    }

    public struct RelayHop: CustomDebugStringConvertible, @unchecked Sendable {
        let kitObject: nw_relay_hop_t

        public var debugDescription: String { "RelayHop \(kitObject)" }

        public init(
            http3RelayEndpoint: NWEndpoint, http2RelayEndpoint: NWEndpoint? = nil,
            tlsOptions: NWProtocolTLS.Options = .init(), additionalHTTPHeaderFields: [String: String] = [:]
        ) {
            kitObject = nw_relay_hop_create(http3RelayEndpoint.nw, http2RelayEndpoint?.nw, tlsOptions.nw)
            add(additionalHTTPHeaderFields)
        }

        public init(
            http2RelayEndpoint: NWEndpoint, tlsOptions: NWProtocolTLS.Options = .init(),
            additionalHTTPHeaderFields: [String: String] = [:]
        ) {
            kitObject = nw_relay_hop_create(nil, http2RelayEndpoint.nw, tlsOptions.nw)
            add(additionalHTTPHeaderFields)
        }

        private func add(_ headers: [String: String]) {
            for (name, value) in headers {
                nw_relay_hop_add_additional_http_header_field(kitObject, name, value)
            }
        }
    }

    public init(relayHops: [RelayHop]) {
        // A relay configuration takes at most two hops.
        kitObject = nw_proxy_config_create_relay(
            relayHops[0].kitObject, relayHops.count > 1 ? relayHops[1].kitObject : nil
        )
    }

    public init(
        obliviousHTTPRelay: RelayHop, relayResourcePath: String, gatewayKeyConfig: Data, matchDomains: [String]
    ) {
        var empty: UInt8 = 0
        kitObject = gatewayKeyConfig.withUnsafeBytes { bytes in
            withUnsafePointer(to: &empty) { fallback in
                nw_proxy_config_create_oblivious_http(
                    obliviousHTTPRelay.kitObject, relayResourcePath,
                    bytes.bindMemory(to: UInt8.self).baseAddress ?? fallback, bytes.count
                )
            }
        }
        self.matchDomains = matchDomains
    }
}

extension NWParameters {
    public class PrivacyContext: CustomDebugStringConvertible, @unchecked Sendable {
        private let name: String
        let kitObject: nw_privacy_context_t
        private var proxies: [ProxyConfiguration] = []

        public var debugDescription: String { "PrivacyContext \(name)" }

        public static let `default` = PrivacyContext(description: "default")

        public init(description: String) {
            name = description
            kitObject = nw_privacy_context_create(description)
        }

        public func flushCache() { nw_privacy_context_flush_cache(kitObject) }

        public func disableLogging() { nw_privacy_context_disable_logging(kitObject) }

        public enum ResolverConfiguration: CustomDebugStringConvertible, Sendable {
            case tls(_: NWEndpoint, serverAddresses: [NWEndpoint])
            case https(_: URL, serverAddresses: [NWEndpoint])

            public var debugDescription: String {
                switch self {
                case .tls(let endpoint, _): return "tls \(endpoint)"
                case .https(let url, _): return "https \(url)"
                }
            }

            var kitObject: nw_resolver_config_t? {
                let made: nw_resolver_config_t
                let addresses: [NWEndpoint]
                switch self {
                case .tls(let endpoint, let serverAddresses):
                    guard let server = endpoint.nw else { return nil }
                    made = nw_resolver_config_create_tls(server)
                    addresses = serverAddresses
                case .https(let url, let serverAddresses):
                    made = nw_resolver_config_create_https(nw_endpoint_create_url(url.absoluteString))
                    addresses = serverAddresses
                }
                for address in addresses {
                    if let endpoint = address.nw { nw_resolver_config_add_server_address(made, endpoint) }
                }
                return made
            }
        }

        public func requireEncryptedNameResolution(
            _ requireEncryption: Bool, fallbackResolver: ResolverConfiguration?
        ) {
            nw_privacy_context_require_encrypted_name_resolution(
                kitObject, requireEncryption, fallbackResolver?.kitObject
            )
        }

        public var proxyConfigurations: [ProxyConfiguration] {
            get { proxies }
            set {
                proxies = newValue
                nw_privacy_context_clear_proxies(kitObject)
                for proxy in newValue { nw_privacy_context_add_proxy(kitObject, proxy._nw) }
            }
        }
    }

    public final func setPrivacyContext(_ privacyContext: PrivacyContext) {
        nw_parameters_set_privacy_context(nw, privacyContext.kitObject)
    }
}

extension URLSessionConfiguration {
    public var proxyConfigurations: [ProxyConfiguration] {
        get { keptValue(self, proxyKey.pointer, otherwise: []) }
        set {
            keepValue(self, proxyKey.pointer, newValue)
            // Web sessions of this phone go through the shared privacy context.
            NWParameters.PrivacyContext.default.proxyConfigurations = newValue
        }
    }
}
