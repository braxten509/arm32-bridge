// The chainable settings shared by parameters and by parameters built from a protocol stack.
//
// Used by games that build a NetworkConnection, a NetworkListener or a NetworkBrowser.
// Uses the protocol stacks and Swift's Network layer.
//
// Main parts, in order: what can be chained, parameters themselves, parameters built from a stack.

import Foundation
@_exported import Network

public protocol NWParametersProvider {
    var parameters: NWParameters { get }

    func requiredInterface(_ interface: NWInterface) -> Self
    func requiredInterfaceType(_ type: NWInterface.InterfaceType) -> Self
    func prohibitedInterfaces(_ interfaces: [NWInterface]) -> Self
    func prohibitedInterfaceTypes(_ types: [NWInterface.InterfaceType]) -> Self
    func expensivePathsProhibited(_ prohibited: Bool) -> Self
    func constrainedPathsProhibited(_ prohibited: Bool) -> Self
    func noProxiesPreferred(_ preferred: Bool) -> Self
    func localEndpoint(_ endpoint: NWEndpoint?) -> Self
    func localPort(_ port: NWEndpoint.Port) -> Self
    func localEndpointReuseAllowed(_ allowed: Bool) -> Self
    func localOnly(_ local: Bool) -> Self
    func peerToPeerIncluded(_ included: Bool) -> Self
    func dnssecValidationRequired(_ required: Bool) -> Self
    func serviceClass(_ serviceClass: NWParameters.ServiceClass) -> Self
    func multipathServiceType(_ type: NWParameters.MultipathServiceType) -> Self
    func fastOpenAllowed(_ allowed: Bool) -> Self
    func expiredDNSBehavior(_ behavior: NWParameters.ExpiredDNSBehavior) -> Self
    func ultraConstrainedPathsAllowed(_ allowed: Bool) -> Self
}

extension NWParametersProvider {
    private func changing(_ change: (NWParameters) -> Void) -> Self {
        change(parameters)
        return self
    }

    public func requiredInterface(_ interface: NWInterface) -> Self {
        changing { $0.requiredInterface = interface }
    }

    public func requiredInterfaceType(_ type: NWInterface.InterfaceType) -> Self {
        changing { $0.requiredInterfaceType = type }
    }

    public func prohibitedInterfaces(_ interfaces: [NWInterface]) -> Self {
        changing { $0.prohibitedInterfaces = interfaces }
    }

    public func prohibitedInterfaceTypes(_ types: [NWInterface.InterfaceType]) -> Self {
        changing { $0.prohibitedInterfaceTypes = types }
    }

    public func expensivePathsProhibited(_ prohibited: Bool) -> Self {
        changing { $0.prohibitExpensivePaths = prohibited }
    }

    public func constrainedPathsProhibited(_ prohibited: Bool) -> Self {
        changing { $0.prohibitConstrainedPaths = prohibited }
    }

    public func noProxiesPreferred(_ noProxies: Bool) -> Self { changing { $0.preferNoProxies = noProxies } }

    public func localEndpoint(_ endpoint: NWEndpoint?) -> Self {
        changing { $0.requiredLocalEndpoint = endpoint }
    }

    public func localPort(_ port: NWEndpoint.Port) -> Self {
        changing { $0.requiredLocalEndpoint = .hostPort(host: .name("", nil), port: port) }
    }

    public func localEndpointReuseAllowed(_ allowed: Bool) -> Self {
        changing { $0.allowLocalEndpointReuse = allowed }
    }

    public func localOnly(_ local: Bool) -> Self { changing { $0.acceptLocalOnly = local } }

    public func peerToPeerIncluded(_ included: Bool) -> Self { changing { $0.includePeerToPeer = included } }

    public func dnssecValidationRequired(_ required: Bool) -> Self {
        changing { $0.requiresDNSSECValidation = required }
    }

    public func serviceClass(_ serviceClass: NWParameters.ServiceClass) -> Self {
        changing { $0.serviceClass = serviceClass }
    }

    public func multipathServiceType(_ type: NWParameters.MultipathServiceType) -> Self {
        changing { $0.multipathServiceType = type }
    }

    public func fastOpenAllowed(_ allowed: Bool) -> Self { changing { $0.allowFastOpen = allowed } }

    public func expiredDNSBehavior(_ behavior: NWParameters.ExpiredDNSBehavior) -> Self {
        changing { $0.expiredDNSBehavior = behavior }
    }

    public func ultraConstrainedPathsAllowed(_ val: Bool) -> Self {
        changing { $0.allowUltraConstrainedPaths = val }
    }
}

extension NWParameters: NWParametersProvider {
    public final var parameters: NWParameters { self }
}

public struct NWParametersBuilder<Top, each P>: NWParametersProvider
where Top: NetworkProtocolOptions, repeat each P: NetworkProtocolOptions {
    public var parameters: NWParameters
    let top: Top

    private init(boxedStack stack: Any, initial: NWParameters) {
        // With nothing listed below, the stack is the top protocol itself rather than a tuple.
        if let alone = stack as? Top {
            top = alone
        } else {
            top = Mirror(reflecting: stack).children.first!.value as! Top
        }
        var plan = NetworkStackPlan()
        plan.install(stack)
        plan.apply(to: initial)
        parameters = initial
    }

    public static func parameters(
        @ProtocolStackBuilder<Top, repeat each P> _ builder: () -> (Top, repeat each P)
    ) -> NWParametersBuilder<Top, repeat each P> {
        let built: Any = builder()
        return NWParametersBuilder(boxedStack: built, initial: NWParameters())
    }

    public static func parameters(
        initialParameters: NWParameters,
        @ProtocolStackBuilder<Top, repeat each P> _ builder: () -> (Top, repeat each P)
    ) -> NWParametersBuilder<Top, repeat each P> {
        let built: Any = builder()
        return NWParametersBuilder(boxedStack: built, initial: initialParameters)
    }

    public init(auto: () -> (Top, repeat each P)) {
        let built: Any = auto()
        self.init(boxedStack: built, initial: NWParameters())
    }

    public init(@ProtocolStackBuilder<Top, repeat each P> _ builder: () -> (Top, repeat each P)) {
        let built: Any = builder()
        self.init(boxedStack: built, initial: NWParameters())
    }
}
