// What later systems added to connection settings and to listeners.
//
// Used by games that restrict which networks they use or accept incoming connections.
// Uses the nw_parameters, nw_listener and nw_advertise_descriptor calls.
//
// Main parts, in order: connection settings, the listener, the service it announces.

import Dispatch
import Foundation
@_exported import Network

private let attributionKey = KeptKey()
private let groupHandlerKey = KeptKey()

extension NWParameters {
    public final var prohibitConstrainedPaths: Bool {
        get { nw_parameters_get_prohibit_constrained(nw) }
        set { nw_parameters_set_prohibit_constrained(nw, newValue) }
    }

    public final var allowUltraConstrainedPaths: Bool {
        get { nw_parameters_get_allow_ultra_constrained(nw) }
        set { nw_parameters_set_allow_ultra_constrained(nw, newValue) }
    }

    public final var requiresDNSSECValidation: Bool {
        get { nw_parameters_requires_dnssec_validation(nw) }
        set { nw_parameters_set_requires_dnssec_validation(nw, newValue) }
    }

    public enum Attribution: Equatable, Hashable, Sendable {
        case developer
        case user
    }

    public final var attribution: Attribution {
        get { keptValue(self, attributionKey.pointer, otherwise: .developer) }
        set {
            keepValue(self, attributionKey.pointer, newValue)
            nw_parameters_set_attribution(nw, networkChoice(newValue == .developer ? 1 : 2))
        }
    }

    public final class var applicationService: NWParameters {
        NWParameters.wrapping(nw_parameters_create_application_service())
    }
}

/// The type name that marks a service as one an application offers by name.
private let applicationServiceType = "_applicationservice"

private enum ServiceFlags {
    static let lock = NSLock()
    static var keptNames: Set<String> = []
}

extension NWListener.Service {
    private var flagName: String { "\(name ?? "")|\(type)|\(domain ?? "")" }

    public var txtRecordObject: NWTXTRecord? {
        get { txtRecord.map { NWTXTRecord($0) } }
        set { self = NWListener.Service(name: name, type: type, domain: domain, txtRecord: newValue?.data) }
    }

    public var noAutoRename: Bool {
        get {
            ServiceFlags.lock.lock()
            defer { ServiceFlags.lock.unlock() }
            return ServiceFlags.keptNames.contains(flagName)
        }
        set {
            ServiceFlags.lock.lock()
            defer { ServiceFlags.lock.unlock() }
            if newValue {
                ServiceFlags.keptNames.insert(flagName)
            } else {
                ServiceFlags.keptNames.remove(flagName)
            }
        }
    }

    public init(name: String? = nil, type: String, domain: String? = nil, txtRecord: NWTXTRecord) {
        self.init(name: name, type: type, domain: domain, txtRecord: txtRecord.data)
    }

    public init(applicationService: String) {
        self.init(name: applicationService, type: applicationServiceType)
    }
}

extension NWListener {
    private var kitListener: nw_listener_t? { privateField("nw", of: self) }

    public final var state: State {
        privateField("_state", of: self) ?? .setup
    }

    public static let InfiniteConnectionLimit = Int(UInt32.max)

    public final var newConnectionLimit: Int {
        get {
            kitListener.map { Int(nw_listener_get_new_connection_limit($0)) } ?? NWListener.InfiniteConnectionLimit
        }
        set {
            if let listener = kitListener {
                nw_listener_set_new_connection_limit(listener, UInt32(clamping: newValue))
            }
        }
    }

    @preconcurrency
    public final var newConnectionGroupHandler: (@Sendable (_ group: NWConnectionGroup) -> Void)? {
        get { keptValue(self, groupHandlerKey.pointer, otherwise: nil) }
        set {
            keepValue(self, groupHandlerKey.pointer, newValue)
            guard let listener = kitListener else { return }
            guard let handler = newValue else {
                nw_listener_set_new_connection_group_handler(listener, nil)
                return
            }
            let parameters = self.parameters
            nw_listener_set_new_connection_group_handler(listener) { group in
                handler(NWConnectionGroup(group, parameters: parameters))
            }
        }
    }

    public convenience init(applicationService name: String, using parameters: NWParameters = .applicationService)
        throws {
        try self.init(using: parameters)
        announce(applicationService: name)
    }

    public convenience init(service: NWListener.Service, using parameters: NWParameters) throws {
        try self.init(using: parameters)
        if service.type == applicationServiceType {
            announce(applicationService: service.name ?? "")
        } else {
            self.service = service
        }
    }

    private func announce(applicationService name: String) {
        guard let listener = kitListener else { return }
        let descriptor = nw_advertise_descriptor_create_application_service(name)
        nw_listener_set_advertise_descriptor(listener, descriptor)
    }
}
