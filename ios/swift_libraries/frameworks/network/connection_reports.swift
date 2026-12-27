// What a connection can tell about itself: how it was set up and how much it moved.
//
// Used by games that show or record network figures.
// Uses the nw_establishment_report and nw_data_transfer_report calls.
//
// Main parts, in order: how it was set up, how much moved, the other ways to receive, pacing.

import Dispatch
import Foundation
@_exported import Network

private func seconds(_ milliseconds: UInt64) -> TimeInterval { TimeInterval(milliseconds) / 1000 }

extension NWConnection {
    public struct EstablishmentReport: CustomDebugStringConvertible, @unchecked Sendable {
        public var debugDescription: String {
            "EstablishmentReport \(duration)s, \(resolutions.count) lookups, \(handshakes.count) handshakes"
        }

        public let duration: TimeInterval
        public let attemptStartedAfterInterval: TimeInterval
        public let previousAttemptCount: Int
        public let usedProxy: Bool
        public let proxyConfigured: Bool
        public let proxyEndpoint: NWEndpoint?

        public struct Resolution: @unchecked Sendable {
            public enum Source: Sendable {
                case query
                case cache
                case expiredCache
            }

            public let source: Source
            public let duration: TimeInterval
            public let endpointCount: Int
            public let successfulEndpoint: NWEndpoint
            public let preferredEndpoint: NWEndpoint

            public enum DNSProtocol: Sendable {
                case unknown
                case udp
                case tcp
                case tls
                case https
            }

            fileprivate let usedProtocol: DNSProtocol

            public var dnsProtocol: DNSProtocol { usedProtocol }
        }

        public let resolutions: [Resolution]

        public struct Handshake: @unchecked Sendable {
            public let definition: NWProtocolDefinition
            public let handshakeDuration: TimeInterval
            public let handshakeRTT: TimeInterval
        }

        public let handshakes: [Handshake]

        init(_ report: nw_establishment_report_t) {
            duration = seconds(nw_establishment_report_get_duration_milliseconds(report))
            let startedAfter = nw_establishment_report_get_attempt_started_after_milliseconds(report)
            attemptStartedAfterInterval = seconds(startedAfter)
            previousAttemptCount = Int(nw_establishment_report_get_previous_attempt_count(report))
            usedProxy = nw_establishment_report_get_used_proxy(report)
            proxyConfigured = nw_establishment_report_get_proxy_configured(report)
            proxyEndpoint = NWEndpoint(nw_establishment_report_copy_proxy_endpoint(report))
            var lookups: [Resolution] = []
            nw_establishment_report_enumerate_resolution_reports(report) { entry in
                let nowhere = NWEndpoint.hostPort(host: "0.0.0.0", port: .any)
                let source: Resolution.Source
                switch nw_resolution_report_get_source(entry) {
                case nw_report_resolution_source_cache: source = .cache
                case nw_report_resolution_source_expired_cache: source = .expiredCache
                default: source = .query
                }
                let used: Resolution.DNSProtocol
                switch nw_resolution_report_get_protocol(entry) {
                case nw_report_resolution_protocol_udp: used = .udp
                case nw_report_resolution_protocol_tcp: used = .tcp
                case nw_report_resolution_protocol_tls: used = .tls
                case nw_report_resolution_protocol_https: used = .https
                default: used = .unknown
                }
                lookups.append(Resolution(
                    source: source, duration: seconds(nw_resolution_report_get_milliseconds(entry)),
                    endpointCount: Int(nw_resolution_report_get_endpoint_count(entry)),
                    successfulEndpoint: NWEndpoint(nw_resolution_report_copy_successful_endpoint(entry)) ?? nowhere,
                    preferredEndpoint: NWEndpoint(nw_resolution_report_copy_preferred_endpoint(entry)) ?? nowhere,
                    usedProtocol: used
                ))
                return true
            }
            resolutions = lookups
            var shakes: [Handshake] = []
            nw_establishment_report_enumerate_protocols(report) { definition, duration, roundTrip in
                shakes.append(Handshake(
                    definition: NWProtocolDefinition(definition, "protocol"), handshakeDuration: seconds(duration),
                    handshakeRTT: seconds(roundTrip)
                ))
                return true
            }
            handshakes = shakes
        }
    }

    @preconcurrency
    public final func requestEstablishmentReport(
        queue: DispatchQueue, completion: @escaping @Sendable (_ report: EstablishmentReport?) -> Void
    ) {
        nw_connection_access_establishment_report(nw, queue) { report in
            completion(report.map(EstablishmentReport.init))
        }
    }

    public struct DataTransferReport: CustomDebugStringConvertible, @unchecked Sendable {
        public var debugDescription: String {
            "DataTransferReport \(duration)s, \(pathReports.count) paths, sent "
                + "\(aggregatePathReport.sentApplicationByteCount), received "
                + "\(aggregatePathReport.receivedApplicationByteCount)"
        }

        public let duration: TimeInterval

        public struct PathReport: @unchecked Sendable {
            public let interface: NWInterface

            fileprivate let radio: NWInterface.RadioType?

            public var radioType: NWInterface.RadioType? { radio }

            public let receivedIPPacketCount: UInt64
            public let sentIPPacketCount: UInt64
            public let receivedTransportByteCount: UInt64
            public let receivedTransportDuplicateByteCount: UInt64
            public let receivedTransportOutOfOrderByteCount: UInt64
            public let sentTransportByteCount: UInt64
            public let retransmittedTransportByteCount: UInt64
            public let transportSmoothedRTT: TimeInterval
            public let transportMinimumRTT: TimeInterval
            public let transportRTTVariance: TimeInterval
            public let receivedApplicationByteCount: UInt64
            public let sentApplicationByteCount: UInt64

            fileprivate init(_ report: nw_data_transfer_report_t, path: UInt32, interface: NWInterface) {
                self.interface = interface
                radio = NWInterface.RadioType(number: networkNumber(
                    nw_data_transfer_report_get_path_radio_type(report, path)
                ))
                receivedIPPacketCount = nw_data_transfer_report_get_received_ip_packet_count(report, path)
                sentIPPacketCount = nw_data_transfer_report_get_sent_ip_packet_count(report, path)
                receivedTransportByteCount = nw_data_transfer_report_get_received_transport_byte_count(report, path)
                receivedTransportDuplicateByteCount =
                    nw_data_transfer_report_get_received_transport_duplicate_byte_count(report, path)
                receivedTransportOutOfOrderByteCount =
                    nw_data_transfer_report_get_received_transport_out_of_order_byte_count(report, path)
                sentTransportByteCount = nw_data_transfer_report_get_sent_transport_byte_count(report, path)
                retransmittedTransportByteCount =
                    nw_data_transfer_report_get_sent_transport_retransmitted_byte_count(report, path)
                transportSmoothedRTT =
                    seconds(nw_data_transfer_report_get_transport_smoothed_rtt_milliseconds(report, path))
                transportMinimumRTT =
                    seconds(nw_data_transfer_report_get_transport_minimum_rtt_milliseconds(report, path))
                transportRTTVariance = seconds(nw_data_transfer_report_get_transport_rtt_variance(report, path))
                receivedApplicationByteCount =
                    nw_data_transfer_report_get_received_application_byte_count(report, path)
                sentApplicationByteCount = nw_data_transfer_report_get_sent_application_byte_count(report, path)
            }
        }

        public let aggregatePathReport: PathReport
        public let pathReports: [PathReport]

        fileprivate init(_ report: nw_data_transfer_report_t, fallback: NWInterface) {
            duration = seconds(nw_data_transfer_report_get_duration_milliseconds(report))
            var paths: [PathReport] = []
            for index in 0..<nw_data_transfer_report_get_path_count(report) {
                let found: nw_interface_t? = nw_data_transfer_report_copy_path_interface(report, index)
                paths.append(PathReport(report, path: index, interface: found.map { NWInterface($0) } ?? fallback))
            }
            pathReports = paths
            aggregatePathReport = PathReport(report, path: UInt32.max, interface: paths.first?.interface ?? fallback)
        }
    }

    public class PendingDataTransferReport: @unchecked Sendable {
        private let report: nw_data_transfer_report_t
        private let fallback: NWInterface?

        fileprivate init(_ report: nw_data_transfer_report_t, fallback: NWInterface?) {
            self.report = report
            self.fallback = fallback
        }

        @preconcurrency
        public func collect(
            queue: DispatchQueue, completion: @escaping @Sendable (_ report: DataTransferReport) -> Void
        ) {
            nw_data_transfer_report_collect(report, queue) { done in
                guard let interface = self.fallback ?? NWInterface("lo0") else { return }
                completion(DataTransferReport(done, fallback: interface))
            }
        }
    }

    public final func startDataTransferReport() -> PendingDataTransferReport {
        PendingDataTransferReport(
            nw_connection_create_new_data_transfer_report(nw), fallback: currentPath?.availableInterfaces.first
        )
    }

    @preconcurrency
    public final func receiveDiscontiguous(
        minimumIncompleteLength: Int, maximumLength: Int,
        completion: @escaping @Sendable (
            _ content: DispatchData?, _ contentContext: NWConnection.ContentContext?, _ isComplete: Bool,
            _ error: NWError?
        ) -> Void
    ) {
        nw_connection_receive(nw, UInt32(clamping: minimumIncompleteLength), UInt32(clamping: maximumLength)) {
            content, context, complete, error in
            completion(content.map { $0 as DispatchData }, ContentContext(context), complete, NWError(error))
        }
    }

    @preconcurrency
    public final func receiveMessageDiscontiguous(
        completion: @escaping @Sendable (
            _ content: DispatchData?, _ contentContext: NWConnection.ContentContext?, _ isComplete: Bool,
            _ error: NWError?
        ) -> Void
    ) {
        nw_connection_receive_message(nw) { content, context, complete, error in
            completion(content.map { $0 as DispatchData }, ContentContext(context), complete, NWError(error))
        }
    }
}

extension NWProtocolTCP.Metadata {
    public func setMaximumPacingRateBytesPerSecond(_ maximumPacingRateBytesPerSecond: UInt64?) {
        typealias Setter = @convention(c) (AnyObject, UInt64) -> Void
        let setter = networkFunction("nw_tcp_set_maximum_pacing_rate", as: Setter.self)
        setter?(nw as AnyObject, maximumPacingRateBytesPerSecond ?? 0)
    }
}
