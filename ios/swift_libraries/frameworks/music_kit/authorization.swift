// Permission, subscription, tokens and data requests on a phone with no Apple Music.
//
// Used by programs before they show or play music.
// Uses the user defaults to remember that the program has asked.
//
// Main parts, in order: authorization, the subscription and the errors' words, tokens, data requests.

import Foundation

public struct MusicAuthorization {
    private static let askedKey = "gamebridge.musickit.asked"

    public static var currentStatus: MusicAuthorization.Status {
        // A program that does not say why it wants the music can't ask, and has no access.
        guard Bundle.main.object(forInfoDictionaryKey: "NSAppleMusicUsageDescription") != nil else {
            return .denied
        }
        return UserDefaults.standard.bool(forKey: askedKey) ? .denied : .notDetermined
    }

    public static func request() async -> MusicAuthorization.Status {
        UserDefaults.standard.set(true, forKey: askedKey)
        return .denied
    }
}

extension MusicAuthorization {
    public enum Status: String, Sendable {
        case notDetermined
        case denied
        case restricted
        case authorized
    }
}

extension MusicAuthorization.Status: CustomStringConvertible {
    public var description: String { return "." + rawValue }
}

public struct MusicSubscription: Equatable, Hashable, Sendable, CustomStringConvertible {
    public let canPlayCatalogContent: Bool
    public let canBecomeSubscriber: Bool
    public let hasCloudLibraryEnabled: Bool

    static var absent: MusicSubscription {
        return MusicSubscription(
            canPlayCatalogContent: false, canBecomeSubscriber: false, hasCloudLibraryEnabled: false)
    }

    public static var current: MusicSubscription {
        get async throws { return absent }
    }

    public var description: String {
        return "MusicSubscription(canPlayCatalogContent: \(canPlayCatalogContent), canBecomeSubscriber: "
            + "\(canBecomeSubscriber), hasCloudLibraryEnabled: \(hasCloudLibraryEnabled))"
    }
}

extension MusicSubscription {
    /// Tells what the subscription is, once: it can't change on this phone.
    public struct Updates: AsyncSequence {
        public typealias Element = MusicSubscription

        public struct Iterator: AsyncIteratorProtocol {
            private var isTold = false

            public mutating func next() async -> MusicSubscription? {
                guard !isTold else { return nil }
                isTold = true
                return .absent
            }

            public typealias __AsyncIteratorProtocol_Failure = Never
        }

        public func makeAsyncIterator() -> MusicSubscription.Updates.Iterator { return Iterator() }

        public typealias __AsyncSequence_Failure = Never
    }

    public static var subscriptionUpdates: MusicSubscription.Updates { return Updates() }
}

extension MusicSubscription {
    public enum Error: String, LocalizedError, Sendable {
        case unknown
        case permissionDenied
        case privacyAcknowledgementRequired

        private var words: MusicProblem {
            switch self {
            case .unknown: return .unknown
            case .permissionDenied: return .permissionDenied
            case .privacyAcknowledgementRequired: return .privacyAcknowledgementRequired
            }
        }

        public var errorDescription: String? { return words.title }
        public var failureReason: String? { return words.reason }
        public var recoverySuggestion: String? { return words.remedy }
        public var helpAnchor: String? { return nil }
    }
}

extension MusicSubscription.Error: CustomStringConvertible {
    public var description: String { return "." + rawValue }
}

// What an error of Apple Music says: what happened, why, and what the person can do.
private struct MusicProblem {
    let title: String
    let reason: String?
    let remedy: String?

    static let unknown = MusicProblem(title: "Unknown error", reason: nil, remedy: nil)
    static let permissionDenied = MusicProblem(
        title: "Permission denied",
        reason: "This app is not allowed to access your Apple Music data.",
        remedy: "You can grant this app access to your Apple Music data in your privacy settings.")
    static let privacyAcknowledgementRequired = MusicProblem(
        title: "Privacy acknowledgement required",
        reason: "A new privacy policy for Apple Music is available for you to review in the Music app.",
        remedy: "You can review and accept the most recent privacy policy for Apple Music in the Music app.")
    static let userTokenRevoked = MusicProblem(
        title: "User token revoked", reason: "You revoked access to your Apple Music data for this app.",
        remedy: nil)
    static let userNotSignedIn = MusicProblem(
        title: "User not signed in", reason: "You are not signed in with an Apple Account in the Music app.",
        remedy: "You can sign in to your account in the Music app.")
    static let developerTokenRequestFailed = MusicProblem(
        title: "Failed to request developer token",
        reason: "An error was encountered upon retrieving a developer token for MusicKit.",
        remedy: "Make sure the developer of this app has properly enrolled into the MusicKit App Service in the "
            + "Apple developer portal.")
    static let userTokenRequestFailed = MusicProblem(
        title: "Failed to request user token",
        reason: "Your account might not have an active Apple Music subscription.",
        remedy: "You can begin a free trial for Apple Music in the Music app.")
}

// MARK: Tokens

public struct MusicTokenRequestOptions: OptionSet, Sendable {
    public init(rawValue: Int) { self.rawValue = rawValue }
    public let rawValue: Int
    public static let ignoreCache = MusicTokenRequestOptions(rawValue: 1)
}

public protocol MusicDeveloperTokenProvider: Sendable {
    func developerToken(options: MusicTokenRequestOptions) async throws -> String
}

open class MusicUserTokenProvider {
    public init() {}

    public func userToken(for developerToken: String, options: MusicTokenRequestOptions) async throws -> String {
        throw MusicTokenRequestError.permissionDenied
    }
}

public typealias MusicTokenProvider = MusicUserTokenProvider & MusicDeveloperTokenProvider

public class DefaultMusicTokenProvider: MusicTokenProvider, @unchecked Sendable {
    public func developerToken(options: MusicTokenRequestOptions) async throws -> String {
        throw MusicTokenRequestError.developerTokenRequestFailed
    }

    public override init() { super.init() }
}

public enum MusicTokenRequestError: String, LocalizedError, Sendable, CustomStringConvertible {
    case unknown
    case permissionDenied
    case userTokenRevoked
    case userNotSignedIn
    case privacyAcknowledgementRequired
    case developerTokenRequestFailed
    case userTokenRequestFailed

    private var words: MusicProblem {
        switch self {
        case .unknown: return .unknown
        case .permissionDenied: return .permissionDenied
        case .userTokenRevoked: return .userTokenRevoked
        case .userNotSignedIn: return .userNotSignedIn
        case .privacyAcknowledgementRequired: return .privacyAcknowledgementRequired
        case .developerTokenRequestFailed: return .developerTokenRequestFailed
        case .userTokenRequestFailed: return .userTokenRequestFailed
        }
    }

    public var errorDescription: String? { return words.title }
    public var failureReason: String? { return words.reason }
    public var recoverySuggestion: String? { return words.remedy }
    public var helpAnchor: String? { return nil }
    public var description: String { return "." + rawValue }
}

// MARK: Data requests

public struct MusicDataRequest: Equatable, Hashable, Sendable {
    public init(urlRequest: URLRequest) { self.urlRequest = urlRequest }

    public let urlRequest: URLRequest

    public func response() async throws -> MusicDataResponse {
        throw MusicTokenRequestError.permissionDenied
    }

    public static var currentCountryCode: String {
        get async throws { throw MusicTokenRequestError.permissionDenied }
    }

    nonisolated(unsafe) public static var tokenProvider: any MusicTokenProvider = DefaultMusicTokenProvider()
}

extension MusicDataRequest: CustomStringConvertible {
    public var description: String {
        return "MusicDataRequest(\(urlRequest.url?.absoluteString ?? ""))"
    }
}

extension MusicDataRequest {
    public struct Error: Swift.Error, Sendable {
        public let status: Int
        public let code: Int
        public let title: String
        public let detailText: String
        public let id: String
        public let source: MusicDataRequest.Error.Source?
        public let originalResponse: MusicDataResponse

        public enum Source: Equatable, Sendable {
            case parameter(String)
        }
    }
}

extension MusicDataRequest.Error: CustomStringConvertible {
    public var description: String { return "MusicDataRequest.Error(\(status), \(code), \(title))" }
}

extension MusicDataRequest.Error.Source: CustomStringConvertible {
    public var description: String {
        switch self {
        case .parameter(let name): return "parameter " + name
        }
    }
}

public struct MusicDataResponse: Equatable, Hashable, Sendable {
    public let data: Data
    public let urlResponse: HTTPURLResponse
}

extension MusicDataResponse: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return "MusicDataResponse(\(urlResponse.statusCode), \(data.count) bytes)" }
    public var debugDescription: String { return description }
}
