// Connection groups: one object for many connections, to a multicast group or over one multiplexed link.
//
// Used by games that find or talk to many players at once, and by QUIC.
// Uses the nw_group_descriptor and nw_connection_group calls.
//
// Main parts, in order: the two kinds of group, the group, its messages, connections taken from a group.

import Dispatch
import Foundation
@_exported import Network

public protocol NWGroupDescriptor: AnyObject, Sendable {
    var members: [NWEndpoint] { get }
}

/// The C descriptor behind one of the two kinds of group.
protocol NetworkGroupBacking {
    var kitDescriptor: nw_group_descriptor_t { get }
}

private func groupMembers(_ descriptor: nw_group_descriptor_t) -> [NWEndpoint] {
    var members: [NWEndpoint] = []
    nw_group_descriptor_enumerate_endpoints(descriptor) { endpoint in
        if let member = NWEndpoint(endpoint) { members.append(member) }
        return true
    }
    return members
}

public class NWMulticastGroup: NWGroupDescriptor, NetworkGroupBacking, @unchecked Sendable {
    let kitDescriptor: nw_group_descriptor_t

    public var members: [NWEndpoint] { groupMembers(kitDescriptor) }

    public final let sourceFilter: NWEndpoint?
    public final let isUnicastDisabled: Bool

    public init(
        for groupAddresses: [NWEndpoint], from: NWEndpoint? = nil, disableUnicast: Bool = false
    ) throws {
        guard let first = groupAddresses.first?.nw else { throw NWError.posix(.EINVAL) }
        kitDescriptor = nw_group_descriptor_create_multicast(first)
        for address in groupAddresses.dropFirst() {
            guard let endpoint = address.nw, nw_group_descriptor_add_endpoint(kitDescriptor, endpoint) else {
                throw NWError.posix(.EINVAL)
            }
        }
        sourceFilter = from
        isUnicastDisabled = disableUnicast
        if let source = from?.nw { nw_multicast_group_descriptor_set_specific_source(kitDescriptor, source) }
        nw_multicast_group_descriptor_set_disable_unicast_traffic(kitDescriptor, disableUnicast)
    }
}

public class NWMultiplexGroup: NWGroupDescriptor, NetworkGroupBacking, @unchecked Sendable {
    let kitDescriptor: nw_group_descriptor_t

    public var members: [NWEndpoint] { groupMembers(kitDescriptor) }

    public init(to: NWEndpoint) {
        kitDescriptor = nw_group_descriptor_create_multiplex(to.nw!)
    }
}

public final class NWConnectionGroup: CustomDebugStringConvertible {
    public final var debugDescription: String { "NWConnectionGroup \(kitObject)" }

    public enum State: Equatable, Sendable {
        case setup
        case waiting(NWError)
        case ready
        case failed(NWError)
        case cancelled
    }

    public final private(set) var state = State.setup

    private var stateHandler: (@Sendable (_ state: State) -> Void)?
    private var connectionHandler: (@Sendable (_ connection: NWConnection) -> Void)?

    public final let descriptor: any NWGroupDescriptor
    public final let parameters: NWParameters
    public final private(set) var queue: DispatchQueue?

    let kitObject: nw_connection_group_t

    public init(with descriptor: any NWGroupDescriptor, using parameters: NWParameters) {
        self.descriptor = descriptor
        self.parameters = parameters
        let backing = descriptor as! any NetworkGroupBacking
        kitObject = nw_connection_group_create(backing.kitDescriptor, parameters.nw)
        watchState()
    }

    init(_ kitObject: nw_connection_group_t, parameters: NWParameters) {
        self.kitObject = kitObject
        self.parameters = parameters
        descriptor = NWMultiplexGroup(to: .hostPort(host: "0.0.0.0", port: .any))
        watchState()
    }

    // The handler stays with the C object until cancel, so the group lives until then.
    private func watchState() {
        nw_connection_group_set_state_changed_handler(kitObject) { state, error in
            let reason = NWError(error) ?? NWError.posix(.EINVAL)
            switch state {
            case nw_connection_group_state_waiting: self.state = .waiting(reason)
            case nw_connection_group_state_ready: self.state = .ready
            case nw_connection_group_state_failed: self.state = .failed(reason)
            case nw_connection_group_state_cancelled: self.state = .cancelled
            default: return
            }
            self.stateHandler?(self.state)
        }
    }

    @preconcurrency public final var stateUpdateHandler: (@Sendable (_ state: State) -> Void)? {
        get { stateHandler }
        set { stateHandler = newValue }
    }

    public final func metadata(definition: NWProtocolDefinition) -> NWProtocolMetadata? {
        let found: nw_protocol_metadata_t? = nw_connection_group_copy_protocol_metadata(kitObject, definition.nw)
        return found.map(specificMetadata)
    }

    public class Message: NWConnection.ContentContext, @unchecked Sendable {
        public static let `default` = Message(identifier: "message")

        weak var group: NWConnectionGroup?

        override public init(
            identifier: String, expiration: UInt64 = 0, priority: Double = 0.5, isFinal: Bool = false,
            antecedent: NWConnection.ContentContext? = nil, metadata: [NWProtocolMetadata]? = []
        ) {
            super.init(
                identifier: identifier, expiration: expiration, priority: priority, isFinal: isFinal,
                antecedent: antecedent, metadata: metadata
            )
        }

        public init(nw: nw_content_context_t) {
            super.init(nw)!
        }

        public var remoteEndpoint: NWEndpoint? {
            group.flatMap { NWEndpoint(nw_connection_group_copy_remote_endpoint_for_message($0.kitObject, nw)) }
        }

        public var localEndpoint: NWEndpoint? {
            group.flatMap { NWEndpoint(nw_connection_group_copy_local_endpoint_for_message($0.kitObject, nw)) }
        }

        public func metadata(definition: NWProtocolDefinition) -> NWProtocolMetadata? {
            guard let group = group else { return nil }
            let found: nw_protocol_metadata_t? =
                nw_connection_group_copy_protocol_metadata_for_message(group.kitObject, nw, definition.nw)
            return found.map(specificMetadata)
        }

        public var path: NWPath? {
            guard let group = group else { return nil }
            let found: nw_path_t? = nw_connection_group_copy_path_for_message(group.kitObject, nw)
            return found.map { NWPath($0) }
        }

        public func reply(content: Data?, message: Message = .default) {
            guard let group = group else { return }
            nw_connection_group_reply(
                group.kitObject, nw, message.nw, content.map(networkDispatchData)
            )
        }

        public func extractConnection() -> NWConnection? {
            group?.connection(for: nw)
        }
    }

    @preconcurrency
    public final func setReceiveHandler(
        maximumMessageSize: Int = Int.max, rejectOversizedMessages: Bool = true,
        handler: (@Sendable (_ message: Message, _ content: Data?, _ isComplete: Bool) -> Void)?
    ) {
        guard let handler = handler else {
            nw_connection_group_set_receive_handler(kitObject, 0, rejectOversizedMessages, nil)
            return
        }
        let limit = UInt32(clamping: maximumMessageSize)
        nw_connection_group_set_receive_handler(kitObject, limit, rejectOversizedMessages) { content, context,
            complete in
            let message = Message(nw: context)
            message.group = self
            handler(message, networkData(content), complete)
        }
    }

    @preconcurrency
    public final func send(
        content: Data?, to: NWEndpoint? = nil, message: Message = .default,
        completion: @escaping (_ error: NWError?) -> Void
    ) {
        nw_connection_group_send_message(kitObject, content.map(networkDispatchData), to?.nw, message.nw) { error in
            completion(NWError(error))
        }
    }

    @preconcurrency
    public final var newConnectionHandler: (@Sendable (_ connection: NWConnection) -> Void)? {
        get { connectionHandler }
        set {
            connectionHandler = newValue
            guard let handler = newValue else {
                nw_connection_group_set_new_connection_handler(kitObject, nil)
                return
            }
            nw_connection_group_set_new_connection_handler(kitObject) { [weak self] found in
                guard let self = self else { return }
                if let connection = NWConnection(using: self.parameters, inbound: found) { handler(connection) }
            }
        }
    }

    public final func extract(connectionTo: NWEndpoint? = nil, using: NWProtocolOptions? = nil) -> NWConnection? {
        let made: nw_connection_t? = nw_connection_group_extract_connection(kitObject, connectionTo?.nw, using?.nw)
        return made.flatMap { NWConnection(using: parameters, inbound: $0) }
    }

    fileprivate func connection(for message: nw_content_context_t) -> NWConnection? {
        let made: nw_connection_t? = nw_connection_group_extract_connection_for_message(kitObject, message)
        return made.flatMap { NWConnection(using: parameters, inbound: $0) }
    }

    public final func reinsert(connection: NWConnection) -> Bool {
        nw_connection_group_reinsert_extracted_connection(kitObject, connection.nw)
    }

    public final func start(queue: DispatchQueue) {
        self.queue = queue
        nw_connection_group_set_queue(kitObject, queue)
        nw_connection_group_start(kitObject)
    }

    public final func cancel() {
        nw_connection_group_cancel(kitObject)
    }
}

extension NWConnectionGroup: @unchecked Sendable {}

extension NWConnection {
    public convenience init?(message: NWConnectionGroup.Message) {
        let made: nw_connection_t? = message.group.flatMap {
            nw_connection_group_extract_connection_for_message($0.kitObject, message.nw)
        }
        guard let group = message.group, let found = made else { return nil }
        self.init(using: group.parameters, inbound: found)
    }

    public convenience init?(from: NWConnectionGroup, to: NWEndpoint? = nil, using: NWProtocolOptions? = nil) {
        let made: nw_connection_t? = nw_connection_group_extract_connection(from.kitObject, to?.nw, using?.nw)
        guard let found = made else { return nil }
        self.init(using: from.parameters, inbound: found)
    }
}
