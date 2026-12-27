// Looks for services that other devices announce on the local network.
//
// Used by games that find nearby players.
// Uses the nw_browser calls, and NWParameters' own C object.
//
// Main parts, in order: what to look for, one result and its changes, state, the browser.

import Foundation
@_exported import Network

public final class NWBrowser: CustomDebugStringConvertible {
    public enum Descriptor: Sendable {
        case bonjour(type: String, domain: String?)
        case bonjourWithTXTRecord(type: String, domain: String?)
        case applicationService(name: String)
    }

    public struct Result: Hashable, Sendable {
        public let endpoint: NWEndpoint
        public let interfaces: [NWInterface]
        public let metadata: Metadata

        public enum Metadata: Equatable, CustomDebugStringConvertible, Sendable {
            case none
            case bonjour(_: NWTXTRecord)

            public var debugDescription: String {
                switch self {
                case .none: return "<none>"
                case .bonjour(let record): return record.debugDescription
                }
            }
        }

        public static func == (lhs: Result, rhs: Result) -> Bool {
            lhs.endpoint == rhs.endpoint && lhs.interfaces == rhs.interfaces && lhs.metadata == rhs.metadata
        }

        public func hash(into hasher: inout Hasher) {
            hasher.combine(endpoint)
        }

        public enum Change: Hashable, Sendable {
            case identical
            case added(Result)
            case removed(Result)
            case changed(old: Result, new: Result, flags: Flags)

            public struct Flags: OptionSet, Hashable, Sendable {
                public let rawValue: UInt8

                public init(rawValue: UInt8) { self.rawValue = rawValue }

                public static let identical = Flags(rawValue: 1)
                public static let interfaceAdded = Flags(rawValue: 2)
                public static let interfaceRemoved = Flags(rawValue: 4)
                public static let metadataChanged = Flags(rawValue: 8)
            }

            public init(between old: Result?, _ new: Result?) {
                switch (old, new) {
                case (nil, let new?): self = .added(new)
                case (let old?, nil): self = .removed(old)
                case (let old?, let new?) where old != new:
                    var flags: Flags = []
                    if new.interfaces.contains(where: { !old.interfaces.contains($0) }) {
                        flags.insert(.interfaceAdded)
                    }
                    if old.interfaces.contains(where: { !new.interfaces.contains($0) }) {
                        flags.insert(.interfaceRemoved)
                    }
                    if old.metadata != new.metadata { flags.insert(.metadataChanged) }
                    self = .changed(old: old, new: new, flags: flags)
                default: self = .identical
                }
            }
        }
    }

    public enum State: Equatable, Sendable {
        case setup
        case ready
        case failed(NWError)
        case cancelled
        case waiting(NWError)
    }

    public final let descriptor: Descriptor
    public final let parameters: NWParameters
    public final private(set) var state = State.setup
    public final private(set) var browseResults: Set<Result> = []
    public final private(set) var queue: DispatchQueue?
    @preconcurrency public final var stateUpdateHandler: (@Sendable (_ newState: State) -> Void)?
    @preconcurrency public final var browseResultsChangedHandler:
        (@Sendable (_ newResults: Set<Result>, _ changes: Set<Result.Change>) -> Void)?

    private let browser: nw_browser_t
    private var pendingChanges: Set<Result.Change> = []

    public init(for descriptor: Descriptor, using parameters: NWParameters) {
        self.descriptor = descriptor
        self.parameters = parameters
        let wanted: nw_browse_descriptor_t
        switch descriptor {
        case .bonjour(let type, let domain):
            wanted = nw_browse_descriptor_create_bonjour_service(type, domain)
        case .bonjourWithTXTRecord(let type, let domain):
            wanted = nw_browse_descriptor_create_bonjour_service(type, domain)
            nw_browse_descriptor_set_include_txt_record(wanted, true)
        case .applicationService(let name):
            wanted = nw_browse_descriptor_create_application_service(name)
        }
        browser = nw_browser_create(wanted, parameters.nw)
    }

    public var debugDescription: String { "NWBrowser \(descriptor) \(state)" }

    public final func start(queue: DispatchQueue) {
        self.queue = queue
        nw_browser_set_queue(browser, queue)
        nw_browser_set_state_changed_handler(browser) { [weak self] state, error in
            guard let self = self else { return }
            let reason = error.map(browseError) ?? NWError.posix(.EINVAL)
            switch state {
            case nw_browser_state_ready: self.state = .ready
            case nw_browser_state_failed: self.state = .failed(reason)
            case nw_browser_state_cancelled: self.state = .cancelled
            case nw_browser_state_waiting: self.state = .waiting(reason)
            default: return
            }
            self.stateUpdateHandler?(self.state)
        }
        // The handler stays with the C object until cancel, so the browser lives until then.
        nw_browser_set_browse_results_changed_handler(browser) { old, new, complete in
            let change = nw_browse_result_get_changes(old, new)
            let added = (change & UInt64(nw_browse_result_change_result_added)) != 0
            let removed = (change & UInt64(nw_browse_result_change_result_removed)) != 0
            let previous = added ? nil : browseResult(old)
            let current = removed ? nil : browseResult(new)
            self.record(previous, current, complete: complete)
        }
        nw_browser_start(browser)
    }

    private func record(_ old: Result?, _ new: Result?, complete: Bool) {
        if let old = old { browseResults.remove(old) }
        if let new = new { browseResults.insert(new) }
        let change = Result.Change(between: old, new)
        if change != .identical { pendingChanges.insert(change) }
        guard complete else { return }
        let changes = pendingChanges
        pendingChanges = []
        browseResultsChangedHandler?(browseResults, changes)
    }

    public final func cancel() {
        nw_browser_cancel(browser)
    }
}

extension NWBrowser: @unchecked Sendable {}

private func browseError(_ error: nw_error_t) -> NWError {
    let code = nw_error_get_error_code(error)
    switch nw_error_get_error_domain(error) {
    case nw_error_domain_dns: return .dns(DNSServiceErrorType(code))
    case nw_error_domain_tls: return .tls(OSStatus(code))
    default: return .posix(POSIXErrorCode(rawValue: code) ?? .EINVAL)
    }
}

private func browseResult(_ result: nw_browse_result_t) -> NWBrowser.Result {
    let found = nw_browse_result_copy_endpoint(result)
    let endpoint = NWEndpoint.service(
        name: String(cString: nw_endpoint_get_bonjour_service_name(found)),
        type: String(cString: nw_endpoint_get_bonjour_service_type(found)),
        domain: String(cString: nw_endpoint_get_bonjour_service_domain(found)),
        interface: nil)
    var metadata = NWBrowser.Result.Metadata.none
    if let record = nw_browse_result_copy_txt_record_object(result) {
        var bytes = Data()
        _ = nw_txt_record_access_bytes(record) { start, length in
            bytes = Data(bytes: start, count: length)
            return true
        }
        metadata = .bonjour(NWTXTRecord(bytes))
    }
    return NWBrowser.Result(endpoint: endpoint, interfaces: [], metadata: metadata)
}
