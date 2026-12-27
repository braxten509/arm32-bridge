// The QUIC protocol: its options, the metadata of a connection or stream, and parameters for it.
//
// Used by games that move data over QUIC.
// Uses the nw_quic calls.
//
// Main parts, in order: options, the error an application sends, metadata, parameters.

import Dispatch
import Foundation
import Security
@_exported import Network

private let quicKey = KeptKey()

/// What was set on QUIC options, kept because the C side only takes values.
struct QUICSettings {
    var alpn: [String] = []
    var direction = NWProtocolQUIC.Options.Direction.bidirectional
    var numbers: [Int: Int] = [:]
    var isDatagram = false
}

public class NWProtocolQUIC: NWProtocol {
    public static let definition = NWProtocolDefinition(nw_protocol_copy_quic_definition(), "quic")

    public class Options: NWProtocolOptions {
        public init() {
            super.init(nw_quic_create_options())
        }

        public convenience init(alpn: [String]) {
            self.init()
            self.alpn = alpn
        }

        override internal init(_ nw: nw_protocol_options_t) {
            super.init(nw)
        }

        private var settings: QUICSettings {
            get { keptValue(self, quicKey.pointer, otherwise: QUICSettings()) }
            set { keepValue(self, quicKey.pointer, newValue) }
        }

        public var alpn: [String] {
            get { settings.alpn }
            set {
                for name in newValue where !settings.alpn.contains(name) {
                    nw_quic_add_tls_application_protocol(nw, name)
                }
                settings.alpn = newValue
            }
        }

        public enum Direction: Sendable {
            case bidirectional
            case unidirectional
        }

        public var direction: Direction {
            get { settings.direction }
            set {
                settings.direction = newValue
                nw_quic_set_stream_is_unidirectional(nw, newValue == .unidirectional)
            }
        }

        public var isDatagram: Bool {
            get { settings.isDatagram }
            set {
                settings.isDatagram = newValue
                nw_quic_set_stream_is_datagram(nw, newValue)
            }
        }

        public var securityProtocolOptions: sec_protocol_options_t {
            nw_quic_copy_sec_protocol_options(nw)
        }

        private func number(_ place: Int) -> Int { settings.numbers[place] ?? 0 }

        public var idleTimeout: Int {
            get { number(0) }
            set {
                settings.numbers[0] = newValue
                nw_quic_set_idle_timeout(nw, UInt32(clamping: newValue))
            }
        }

        public var maxUDPPayloadSize: Int {
            get { number(1) }
            set {
                settings.numbers[1] = newValue
                nw_quic_set_max_udp_payload_size(nw, UInt16(clamping: newValue))
            }
        }

        public var initialMaxData: Int {
            get { number(2) }
            set {
                settings.numbers[2] = newValue
                nw_quic_set_initial_max_data(nw, UInt64(clamping: newValue))
            }
        }

        public var initialMaxStreamDataBidirectionalRemote: Int {
            get { number(3) }
            set {
                settings.numbers[3] = newValue
                nw_quic_set_initial_max_stream_data_bidirectional_remote(nw, UInt64(clamping: newValue))
            }
        }

        public var initialMaxStreamDataBidirectionalLocal: Int {
            get { number(4) }
            set {
                settings.numbers[4] = newValue
                nw_quic_set_initial_max_stream_data_bidirectional_local(nw, UInt64(clamping: newValue))
            }
        }

        public var initialMaxStreamDataUnidirectional: Int {
            get { number(5) }
            set {
                settings.numbers[5] = newValue
                nw_quic_set_initial_max_stream_data_unidirectional(nw, UInt64(clamping: newValue))
            }
        }

        public var initialMaxStreamsBidirectional: Int {
            get { number(6) }
            set {
                settings.numbers[6] = newValue
                nw_quic_set_initial_max_streams_bidirectional(nw, UInt64(clamping: newValue))
            }
        }

        public var initialMaxStreamsUnidirectional: Int {
            get { number(7) }
            set {
                settings.numbers[7] = newValue
                nw_quic_set_initial_max_streams_unidirectional(nw, UInt64(clamping: newValue))
            }
        }

        public var maxDatagramFrameSize: Int {
            get { number(8) }
            set {
                settings.numbers[8] = newValue
                nw_quic_set_max_datagram_frame_size(nw, UInt16(clamping: newValue))
            }
        }
    }

    public struct ApplicationError: ExpressibleByIntegerLiteral, Sendable {
        public let code: UInt64
        public let reason: String?

        public init(integerLiteral code: UInt64) {
            self.code = code
            reason = nil
        }

        public init(code: UInt64, reason: String? = nil) {
            self.code = code
            self.reason = reason
        }
    }

    public class Metadata: NWProtocolMetadata {
        override internal init(_ nw: nw_protocol_metadata_t) {
            super.init(nw)
        }

        public var securityProtocolMetadata: sec_protocol_metadata_t {
            nw_quic_copy_sec_protocol_metadata(nw)
        }

        public var negotiatedALPN: String? {
            let name: UnsafePointer<CChar>? = sec_protocol_metadata_get_negotiated_protocol(securityProtocolMetadata)
            return name.map { String(cString: $0) }
        }

        public var streamIdentifier: UInt64 { nw_quic_get_stream_id(nw) }

        public var remoteIdleTimeout: Int { Int(nw_quic_get_remote_idle_timeout(nw)) }

        public var applicationError: ApplicationError {
            get {
                let reason: UnsafePointer<CChar>? = nw_quic_get_application_error_reason(nw)
                return ApplicationError(
                    code: nw_quic_get_application_error(nw), reason: reason.map { String(cString: $0) }
                )
            }
            set { nw_quic_set_application_error(nw, newValue.code, newValue.reason) }
        }

        public var streamApplicationErrorCode: UInt64 {
            get { nw_quic_get_stream_application_error(nw) }
            set { nw_quic_set_stream_application_error(nw, newValue) }
        }

        public var localMaxStreamsUnidirectional: Int {
            get { Int(clamping: nw_quic_get_local_max_streams_unidirectional(nw)) }
            set { nw_quic_set_local_max_streams_unidirectional(nw, UInt64(clamping: newValue)) }
        }

        public var remoteMaxStreamsUnidirectional: Int {
            Int(clamping: nw_quic_get_remote_max_streams_unidirectional(nw))
        }

        public var localMaxStreamsBidirectional: Int {
            get { Int(clamping: nw_quic_get_local_max_streams_bidirectional(nw)) }
            set { nw_quic_set_local_max_streams_bidirectional(nw, UInt64(clamping: newValue)) }
        }

        public var remoteMaxStreamsBidirectional: Int {
            Int(clamping: nw_quic_get_remote_max_streams_bidirectional(nw))
        }

        public var usableDatagramFrameSize: Int { Int(nw_quic_get_stream_usable_datagram_frame_size(nw)) }

        public enum KeepAliveBehavior: Sendable {
            case on
            case off
            case seconds(Int)
        }

        public var keepAlive: KeepAliveBehavior {
            get {
                let seconds = Int(nw_quic_get_keepalive_interval(nw))
                if seconds == 0 { return .off }
                return seconds == Int(UInt16.max) ? .on : .seconds(seconds)
            }
            set {
                switch newValue {
                case .on: nw_quic_set_keepalive_interval(nw, UInt16.max)
                case .off: nw_quic_set_keepalive_interval(nw, 0)
                case .seconds(let count): nw_quic_set_keepalive_interval(nw, UInt16(clamping: count))
                }
            }
        }
    }
}

extension NWParameters {
    public convenience init(quic: NWProtocolQUIC.Options) {
        self.init()
        defaultProtocolStack.transportProtocol = quic
    }

    public final class func quic(alpn: [String]) -> NWParameters {
        NWParameters(quic: NWProtocolQUIC.Options(alpn: alpn))
    }

    public final class func quicDatagram(alpn: [String]) -> NWParameters {
        let options = NWProtocolQUIC.Options(alpn: alpn)
        options.isDatagram = true
        options.maxDatagramFrameSize = 65535
        return NWParameters(quic: options)
    }
}
