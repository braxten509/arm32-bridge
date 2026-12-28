// SharePlay on an iPhone that is in no call: an activity can be described, and is never shared.
//
// Used by games that offer to play together over a call.
// Uses nothing: there is no call and no one to share with.
//
// Main parts, in order: the activity, activating it, and the state observer.

import Combine
import Foundation

public protocol GroupActivity: Decodable, Encodable {
    static var activityIdentifier: String { get }
    var metadata: GroupActivityMetadata { get async }
    static func _identifiable(by activityIdentifier: String) -> Bool
    static func _identifiable(by activityIdentifier: String, staticIdentifier: String?) -> Bool
}

extension GroupActivity {
    public static var activityIdentifier: String {
        return (Bundle.main.bundleIdentifier ?? "") + "." + String(describing: Self.self)
    }

    public static func _identifiable(by activityIdentifier: String) -> Bool {
        return Self.activityIdentifier == activityIdentifier
    }

    public static func _identifiable(by activityIdentifier: String, staticIdentifier: String?) -> Bool {
        return _identifiable(by: activityIdentifier)
    }
}

public enum GroupActivityActivationResult: Sendable {
    case activationPreferred
    case activationDisabled
    case cancelled
}

extension GroupActivityActivationResult: Equatable {}
extension GroupActivityActivationResult: Hashable {}

extension GroupActivity {
    public func prepareForActivation() async -> GroupActivityActivationResult { return .activationDisabled }

    /// Answers false: there is no call to start the activity in.
    public func activate() async throws -> Bool { return false }
}

extension GroupActivity {
    public typealias Sessions = GroupSession<Self>.Sessions

    public static func sessions() -> Self.Sessions { return GroupSession<Self>.Sessions() }
}

public final class GroupStateObserver: ObservableObject {
    @Published public private(set) var isEligibleForGroupSession: Bool

    private init(eligible: Bool) { isEligibleForGroupSession = eligible }

    public convenience init() { self.init(eligible: false) }
}
