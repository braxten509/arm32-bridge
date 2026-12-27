// The WebSocket protocol: its options, the metadata of each message and the server's answer.
//
// Used by games that talk to their servers over WebSockets.
// Uses the nw_ws calls.
//
// Main parts, in order: versions, opcodes and close codes, options, metadata, the answer to a request.

import Dispatch
import Foundation
@_exported import Network

public class NWProtocolWebSocket: NWProtocol {
    public static let definition = NWProtocolDefinition(nw_protocol_copy_ws_definition(), "ws")

    public enum Version: Sendable {
        case version13
    }

    public enum Opcode: UInt8, Sendable {
        case cont = 0x0
        case text = 0x1
        case binary = 0x2
        case close = 0x8
        case ping = 0x9
        case pong = 0xA
    }

    public enum CloseCode: Equatable, Sendable {
        public enum Defined: UInt16, Sendable {
            case normalClosure = 1000
            case goingAway = 1001
            case protocolError = 1002
            case unsupportedData = 1003
            case noStatusReceived = 1005
            case abnormalClosure = 1006
            case invalidFramePayloadData = 1007
            case policyViolation = 1008
            case messageTooBig = 1009
            case mandatoryExtension = 1010
            case internalServerError = 1011
            case tlsHandshake = 1015
        }

        case protocolCode(Defined)
        case applicationCode(UInt16)
        case privateCode(UInt16)

        public init(rawValue: UInt16) throws {
            if let known = Defined(rawValue: rawValue) {
                self = .protocolCode(known)
            } else if (3000..<4000).contains(rawValue) {
                self = .applicationCode(rawValue)
            } else if (4000..<5000).contains(rawValue) {
                self = .privateCode(rawValue)
            } else {
                throw NWError.posix(.EINVAL)
            }
        }

        var number: UInt16 {
            switch self {
            case .protocolCode(let known): return known.rawValue
            case .applicationCode(let code), .privateCode(let code): return code
            }
        }
    }

    public class Options: NWProtocolOptions {
        public var autoReplyPing: Bool = false {
            didSet { nw_ws_options_set_auto_reply_ping(nw, autoReplyPing) }
        }

        public var maximumMessageSize: Int = 0 {
            didSet { nw_ws_options_set_maximum_message_size(nw, maximumMessageSize) }
        }

        public var skipHandshake: Bool = false {
            didSet { nw_ws_options_set_skip_handshake(nw, skipHandshake) }
        }

        public init(_ version: Version = .version13) {
            super.init(nw_ws_create_options(nw_ws_version_13))
        }

        override internal init(_ nw: nw_protocol_options_t) {
            super.init(nw)
        }

        public func setAdditionalHeaders(_ headers: [(name: String, value: String)]) {
            for header in headers {
                nw_ws_options_add_additional_header(nw, header.name, header.value)
            }
        }

        public func setSubprotocols(_ subprotocols: [String]) {
            for subprotocol in subprotocols {
                nw_ws_options_add_subprotocol(nw, subprotocol)
            }
        }

        @preconcurrency
        public func setClientRequestHandler(
            _ queue: DispatchQueue,
            handler: @escaping @Sendable (
                _ subprotocols: [String], _ additionalHeaders: [(name: String, value: String)]
            ) -> Response
        ) {
            nw_ws_options_set_client_request_handler(nw, queue) { request in
                var subprotocols: [String] = []
                _ = nw_ws_request_enumerate_subprotocols(request) { name in
                    subprotocols.append(String(cString: name))
                    return true
                }
                var headers: [(name: String, value: String)] = []
                _ = nw_ws_request_enumerate_additional_headers(request) { name, value in
                    headers.append((name: String(cString: name), value: String(cString: value)))
                    return true
                }
                return handler(subprotocols, headers).kitObject
            }
        }
    }

    public class Metadata: NWProtocolMetadata {
        public final let opcode: Opcode

        public init(opcode: Opcode) {
            self.opcode = opcode
            super.init(nw_ws_create_metadata(networkChoice(Int(opcode.rawValue))))
        }

        override internal init(_ nw: nw_protocol_metadata_t) {
            let number = networkNumber(nw_ws_metadata_get_opcode(nw))
            opcode = Opcode(rawValue: UInt8(truncatingIfNeeded: number)) ?? .binary
            super.init(nw)
        }

        public var closeCode: CloseCode {
            get {
                let number = UInt16(truncatingIfNeeded: networkNumber(nw_ws_metadata_get_close_code(nw)))
                return (try? CloseCode(rawValue: number)) ?? .protocolCode(.noStatusReceived)
            }
            set { nw_ws_metadata_set_close_code(nw, networkChoice(Int(newValue.number))) }
        }

        @preconcurrency
        public func setPongHandler(_ queue: DispatchQueue, handler: @escaping @Sendable (NWError?) -> Void) {
            nw_ws_metadata_set_pong_handler(nw, queue) { error in handler(NWError(error)) }
        }

        private var serverResponse: nw_ws_response_t? { nw_ws_metadata_copy_server_response(nw) }

        public var selectedSubprotocol: String? {
            guard let response = serverResponse else { return nil }
            let chosen: UnsafePointer<CChar>? = nw_ws_response_get_selected_subprotocol(response)
            return chosen.map { String(cString: $0) }
        }

        public var additionalServerHeaders: [(String, String)]? {
            guard let response = serverResponse else { return nil }
            var headers: [(String, String)] = []
            _ = nw_ws_response_enumerate_additional_headers(response) { name, value in
                headers.append((String(cString: name), String(cString: value)))
                return true
            }
            return headers
        }
    }

    public struct Response: Sendable {
        public enum Status: Sendable {
            case accept
            case reject
        }

        public let status: Status
        public let subprotocol: String?
        public let additionalHeaders: [(name: String, value: String)]?

        public init(status: Status, subprotocol: String?, additionalHeaders: [(name: String, value: String)]? = nil) {
            self.status = status
            self.subprotocol = subprotocol
            self.additionalHeaders = additionalHeaders
        }

        var kitObject: nw_ws_response_t {
            let wanted = status == .accept ? nw_ws_response_status_accept : nw_ws_response_status_reject
            let response = nw_ws_response_create(wanted, subprotocol)
            for header in additionalHeaders ?? [] {
                nw_ws_response_add_additional_header(response, header.name, header.value)
            }
            return response
        }
    }
}
