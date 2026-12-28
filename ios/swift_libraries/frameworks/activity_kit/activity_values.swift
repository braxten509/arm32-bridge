// The plain values of live activities: what one shows, how it looks, rings and ends, and why it can't start.
//
// Used by apps with Live Activities, and by `activity.swift` beside this file.
// Uses Foundation's localized texts and error protocols.
//
// Main parts, in order: attributes and states, content, alerts, dismissal, push kinds, and errors.

@_exported import ActivityKit
import Foundation

public protocol ActivityAttributes: Decodable, Encodable {
    associatedtype ContentState: Decodable, Encodable, Hashable
}

public enum ActivityStyle {
    case standard
    case transient
}

extension ActivityStyle: Equatable, Hashable {}

public enum ActivityState: Sendable, Codable, Hashable {
    case pending
    case active
    case ended
    case dismissed
    case stale
}

public struct ActivityContent<State> where State: Decodable, State: Encodable, State: Hashable {
    public let state: State
    public let staleDate: Date?
    public let relevanceScore: Double

    public init(state: State, staleDate: Date?, relevanceScore: Double = 0.0) {
        self.state = state
        self.staleDate = staleDate
        self.relevanceScore = relevanceScore
    }
}

extension ActivityContent: Sendable where State: Sendable {}
extension ActivityContent: Codable {}
extension ActivityContent: Equatable {}

extension ActivityContent: CustomStringConvertible {
    public var description: String {
        let stale = staleDate.map { "\($0)" } ?? "nil"
        return ["State: \(state)", "Stale date: \(stale)", "Relevance Score: \(relevanceScore)"].description
    }
}

public struct AlertConfiguration: Equatable, Codable, @unchecked Sendable {
    public var title: LocalizedStringResource
    public var body: LocalizedStringResource
    public var sound: AlertConfiguration.AlertSound

    public init(title: LocalizedStringResource, body: LocalizedStringResource, sound: AlertConfiguration.AlertSound) {
        self.title = title
        self.body = body
        self.sound = sound
    }

    public struct AlertSound: Equatable, Codable, Sendable {
        let name: String?

        /// The sound file's name, for AlarmKit; none for the system's sound.
        public var _gamebridgeName: String? { name }

        public static var `default`: AlertConfiguration.AlertSound { AlertSound(name: nil) }

        public static func named(_ name: String) -> AlertConfiguration.AlertSound { AlertSound(name: name) }

        public static func == (a: AlertConfiguration.AlertSound, b: AlertConfiguration.AlertSound) -> Bool {
            a.name == b.name
        }
    }

    public static func == (a: AlertConfiguration, b: AlertConfiguration) -> Bool {
        a.title == b.title && a.body == b.body && a.sound == b.sound
    }
}

public struct ActivityUIDismissalPolicy: Equatable, Codable, Sendable {
    enum Kind: Equatable, Codable, Sendable {
        case standard
        case immediate
        case after(Date)
    }

    let kind: Kind

    public static let `default` = ActivityUIDismissalPolicy(kind: .standard)
    public static let immediate = ActivityUIDismissalPolicy(kind: .immediate)

    public static func after(_ date: Date) -> ActivityUIDismissalPolicy {
        ActivityUIDismissalPolicy(kind: .after(date))
    }

    public static func == (a: ActivityUIDismissalPolicy, b: ActivityUIDismissalPolicy) -> Bool { a.kind == b.kind }
}

public struct PushType: Equatable, Codable {
    let channel: String?

    public static var token: PushType { PushType(channel: nil) }

    public static func channel(_ name: String) -> PushType { PushType(channel: name) }

    public static func == (a: PushType, b: PushType) -> Bool { a.channel == b.channel }
}

public enum ActivityAuthorizationError: CustomNSError, LocalizedError {
    case attributesTooLarge
    case unsupported
    case denied
    case globalMaximumExceeded
    case targetMaximumExceeded
    case unsupportedTarget
    case visibility
    case persistenceFailure
    case missingProcessIdentifier
    case unentitled
    case malformedActivityIdentifier
    case reconnectNotPermitted

    // Domain, codes and texts are what Apple's answered; there is no `errorDescription` of its own.
    public static var errorDomain: String { "com.apple.ActivityKit.ActivityAuthorization" }

    public var errorCode: Int {
        switch self {
        case .attributesTooLarge: 1
        case .unsupported: 2
        case .denied: 3
        case .globalMaximumExceeded: 4
        case .targetMaximumExceeded: 5
        case .unsupportedTarget: 6
        case .visibility: 7
        case .missingProcessIdentifier: 8
        case .unentitled: 9
        case .persistenceFailure: 10
        case .malformedActivityIdentifier: 11
        case .reconnectNotPermitted: 12
        }
    }

    public var failureReason: String? {
        switch self {
        case .attributesTooLarge: "Request includes ActivityAttributes that exceed the maximum permitted size"
        case .unsupported: "Live Activities are not supported for this type of request"
        case .denied: "User has denied activities for this target"
        case .globalMaximumExceeded: "Maximum number of activities across all targets already exists"
        case .targetMaximumExceeded: "Maximum number of activities for target already exists"
        case .unsupportedTarget: "Target does not include NSSupportsLiveActivities plist key"
        case .visibility: "Target is not foreground"
        case .persistenceFailure: "Activity cannot be persisted"
        case .missingProcessIdentifier: "Requesting process has no processIdentifier"
        case .unentitled: "Requesting process is not entitled to make this request"
        case .malformedActivityIdentifier: "Supplied activity identifier is malformed"
        case .reconnectNotPermitted: "Requesting process is not permitted to reconnect activity"
        }
    }

    public var recoverySuggestion: String? {
        switch self {
        case .attributesTooLarge: "Reduce the size of the ActivityAttributes data"
        case .globalMaximumExceeded, .targetMaximumExceeded: "End another activity if possible"
        case .unsupportedTarget: "Add NSSupportsLiveActivities key to Info.plist with a boolean value of true"
        case .persistenceFailure: "Ensure the device has not filled its storage"
        case .malformedActivityIdentifier: "Activity identifiers should be UUID strings"
        default: nil
        }
    }
}

extension ActivityAuthorizationError: Equatable, Hashable {}
