// What an activity says about itself: its title, picture, kind and how it may be shared.
//
// Used by games that offer SharePlay, which fill this in for every activity.
// Uses only Core Graphics' picture type and Foundation's coders.
//
// Main parts, in order: the description's own kinds, the description, then the older names.

import CoreGraphics
import Foundation

public struct BroadcastOptions: OptionSet, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }

    public static let mirroredVideo = BroadcastOptions(rawValue: 1)
}

public struct SceneAssociationBehavior: Equatable, Sendable {
    fileprivate let kind: String
    fileprivate let identifier: String?

    public static let `default` = SceneAssociationBehavior(kind: "default", identifier: nil)
    public static let none = SceneAssociationBehavior(kind: "none", identifier: nil)

    public static func content(_ contentIdentifier: String) -> SceneAssociationBehavior {
        return SceneAssociationBehavior(kind: "content", identifier: contentIdentifier)
    }
}

public struct GroupActivityMetadata: Sendable {
    public struct ActivityType: Hashable, Sendable {
        fileprivate let name: String

        public static let generic = ActivityType(name: "generic")
        public static let listenTogether = ActivityType(name: "listenTogether")
        public static let watchTogether = ActivityType(name: "watchTogether")
        public static let playTogether = ActivityType(name: "playTogether")
        public static let workoutTogether = ActivityType(name: "workoutTogether")
        public static let shopTogether = ActivityType(name: "shopTogether")
        public static let readTogether = ActivityType(name: "readTogether")
        public static let exploreTogether = ActivityType(name: "exploreTogether")
        public static let learnTogether = ActivityType(name: "learnTogether")
        public static let createTogether = ActivityType(name: "createTogether")
    }

    public struct LifetimePolicy: Hashable, Sendable {
        fileprivate let name: String

        public static let automatic = LifetimePolicy(name: "automatic")
        public static let endsWhenInitiatorLeaves = LifetimePolicy(name: "endsWhenInitiatorLeaves")
    }

    public var type: ActivityType = .generic
    public var title: String?
    public var subtitle: String?
    public var previewImage: CGImage?
    public var fallbackURL: URL?
    public var preferredBroadcastOptions: BroadcastOptions = []
    public var supportsContinuationOnTV: Bool = false
    public var sceneAssociationBehavior: SceneAssociationBehavior = .default
    public var lifetimePolicy: LifetimePolicy = .automatic

    public init() {}
}

extension GroupActivityMetadata: Equatable {
    public static func == (lhs: GroupActivityMetadata, rhs: GroupActivityMetadata) -> Bool {
        return lhs.type == rhs.type && lhs.title == rhs.title && lhs.subtitle == rhs.subtitle
            && lhs.previewImage === rhs.previewImage && lhs.fallbackURL == rhs.fallbackURL
            && lhs.preferredBroadcastOptions == rhs.preferredBroadcastOptions
            && lhs.supportsContinuationOnTV == rhs.supportsContinuationOnTV
            && lhs.sceneAssociationBehavior == rhs.sceneAssociationBehavior
            && lhs.lifetimePolicy == rhs.lifetimePolicy
    }
}

private enum MetadataKey: String, CodingKey {
    case fallbackURL, invitationURL, supportsContinuationOnTV
}

// Apple writes the links and the television choice only; the rest stays on the device that made it.
extension GroupActivityMetadata: Codable {
    public init(from decoder: any Decoder) throws {
        self.init()
        let values = try decoder.container(keyedBy: MetadataKey.self)
        fallbackURL = try values.decodeIfPresent(URL.self, forKey: .fallbackURL)
        supportsContinuationOnTV = try values.decodeIfPresent(Bool.self, forKey: .supportsContinuationOnTV) ?? false
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: MetadataKey.self)
        try values.encode(fallbackURL, forKey: .fallbackURL)
        try values.encodeNil(forKey: .invitationURL)
        try values.encode(supportsContinuationOnTV, forKey: .supportsContinuationOnTV)
    }
}

extension GroupActivityMetadata {
    public enum Experience: Int, Codable {
        case watchTogether, listenTogether
    }

    public var experience: Experience? {
        get {
            if type == .watchTogether { return .watchTogether }
            return type == .listenTogether ? .listenTogether : nil
        }
        set {
            switch newValue {
            case .watchTogether: type = .watchTogether
            case .listenTogether: type = .listenTogether
            case nil: type = .generic
            }
        }
    }

    public var localizedTitle: String? {
        get { return title }
        set { title = newValue }
    }

    public var localizedSubtitle: String? {
        get { return subtitle }
        set { subtitle = newValue }
    }
}
