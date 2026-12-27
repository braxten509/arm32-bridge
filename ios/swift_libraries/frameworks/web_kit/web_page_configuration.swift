// The settings a web page is made with, navigation preferences and the game's own URL schemes.
//
// Used by the web page of this folder.
// Uses the web view's configuration objects.
//
// Main parts, in order: URL schemes, navigation preferences, sensor permission, and settings.

import Foundation

public struct URLScheme: Hashable, Sendable {
    public let rawValue: String

    @MainActor public init?(_ rawValue: String) {
        guard let first = rawValue.first, first.isASCII, first.isLetter,
              rawValue.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || "+-.".contains($0)) }),
              !WKWebView.handlesURLScheme(rawValue)
        else { return nil }
        self.rawValue = rawValue
    }
}

public enum URLSchemeTaskResult: Sendable {
    case response(URLResponse)
    case data(Data)
}

public protocol URLSchemeHandler {
    associatedtype TaskSequence: AsyncSequence
    where Self.TaskSequence.Element == URLSchemeTaskResult, Self.TaskSequence.Failure == any Error

    func reply(for request: URLRequest) -> Self.TaskSequence
}

extension WebPage {
    public struct NavigationPreferences: Sendable {
        public enum ContentMode: Sendable {
            case recommended
            case mobile
            case desktop
        }

        public enum UpgradeToHTTPSPolicy: Sendable {
            case keepAsRequested
            case automaticFallbackToHTTP
            case userMediatedFallbackToHTTP
            case errorOnFailure
        }

        public enum SecurityRestrictionMode: Sendable {
            case none
            case maximizeCompatibility
            case lockdown
        }

        public var preferredContentMode: WebPage.NavigationPreferences.ContentMode = .recommended
        public var allowsContentJavaScript: Bool = true
        public var preferredHTTPSNavigationPolicy: WebPage.NavigationPreferences.UpgradeToHTTPSPolicy =
            .keepAsRequested
        public var securityRestrictionMode: WebPage.NavigationPreferences.SecurityRestrictionMode = .none
        public var alternateRequest: URLRequest?
        public var overrideReferrer: String?
        public var isGlobalPrivacyControlEnabled: Bool = false
        public var allowsJSHandleCreationInPageWorld: Bool = false

        public var isLockdownModeEnabled: Bool {
            get { securityRestrictionMode == .lockdown }
            set { securityRestrictionMode = newValue ? .lockdown : .none }
        }

        public init() {}

        @MainActor func apply(to preferences: WKWebpagePreferences) {
            preferences.preferredContentMode =
                switch preferredContentMode {
                case .recommended: .recommended
                case .mobile: .mobile
                case .desktop: .desktop
                }
            preferences.allowsContentJavaScript = allowsContentJavaScript
            if isLockdownModeEnabled {
                preferences.isLockdownModeEnabled = true
            }
            preferences.preferredHTTPSNavigationPolicy =
                switch preferredHTTPSNavigationPolicy {
                case .keepAsRequested: .keepAsRequested
                case .automaticFallbackToHTTP: .automaticFallbackToHTTP
                case .userMediatedFallbackToHTTP: .userMediatedFallbackToHTTP
                case .errorOnFailure: .errorOnFailure
                }
        }
    }

    public struct DeviceSensorAuthorization {
        public enum Permission: Hashable, Sendable {
            case deviceOrientationAndMotion
            case mediaCapture(WKMediaCaptureType)
        }

        let decide: (Permission, WebPage.FrameInfo, WKSecurityOrigin) async -> WKPermissionDecision

        public init(
            decisionHandler: @escaping (
                WebPage.DeviceSensorAuthorization.Permission, WebPage.FrameInfo, WKSecurityOrigin
            ) async -> WKPermissionDecision
        ) {
            decide = decisionHandler
        }

        public init(decision: WKPermissionDecision) {
            decide = { _, _, _ in decision }
        }
    }

    @MainActor public struct Configuration {
        public var websiteDataStore: WKWebsiteDataStore
        public var userContentController: WKUserContentController
        public var webExtensionController: WKWebExtensionController?
        public var defaultNavigationPreferences: WebPage.NavigationPreferences
        public var urlSchemeHandlers: [URLScheme: any URLSchemeHandler]
        public var deviceSensorAuthorization: WebPage.DeviceSensorAuthorization
        public var applicationNameForUserAgent: String?
        public var limitsNavigationsToAppBoundDomains: Bool
        public var upgradeKnownHostsToHTTPS: Bool
        public var suppressesIncrementalRendering: Bool
        public var allowsAirPlayForMediaPlayback: Bool
        public var loadsSubresources: Bool
        public var allowsInlinePredictions: Bool
        public var supportsAdaptiveImageGlyph: Bool
        public var showsSystemScreenTimeBlockingView: Bool
        public var dataDetectorTypes: WKDataDetectorTypes
        public var ignoresViewportScaleLimits: Bool
        public var mediaPlaybackBehavior: WebPage.Configuration.MediaPlaybackBehavior

        public init() {
            websiteDataStore = .default()
            userContentController = WKUserContentController()
            webExtensionController = nil
            defaultNavigationPreferences = WebPage.NavigationPreferences()
            urlSchemeHandlers = [:]
            deviceSensorAuthorization = WebPage.DeviceSensorAuthorization(decision: .prompt)
            applicationNameForUserAgent = nil
            limitsNavigationsToAppBoundDomains = false
            upgradeKnownHostsToHTTPS = true
            suppressesIncrementalRendering = false
            allowsAirPlayForMediaPlayback = true
            loadsSubresources = true
            allowsInlinePredictions = false
            supportsAdaptiveImageGlyph = false
            showsSystemScreenTimeBlockingView = true
            dataDetectorTypes = []
            ignoresViewportScaleLimits = false
            mediaPlaybackBehavior = .automatic
        }
    }
}

extension WebPage.Configuration {
    public enum MediaPlaybackBehavior: Sendable {
        case automatic
        case allowsInlinePlayback
        case alwaysFullscreen
    }

    func makeViewConfiguration() -> WKWebViewConfiguration {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = websiteDataStore
        configuration.userContentController = userContentController
        if let webExtensionController {
            configuration.webExtensionController = webExtensionController
        }
        defaultNavigationPreferences.apply(to: configuration.defaultWebpagePreferences)
        if let applicationNameForUserAgent {
            configuration.applicationNameForUserAgent = applicationNameForUserAgent
        }
        configuration.limitsNavigationsToAppBoundDomains = limitsNavigationsToAppBoundDomains
        configuration.upgradeKnownHostsToHTTPS = upgradeKnownHostsToHTTPS
        configuration.suppressesIncrementalRendering = suppressesIncrementalRendering
        configuration.allowsAirPlayForMediaPlayback = allowsAirPlayForMediaPlayback
        configuration.dataDetectorTypes = dataDetectorTypes
        configuration.ignoresViewportScaleLimits = ignoresViewportScaleLimits
        if mediaPlaybackBehavior != .automatic {
            configuration.allowsInlineMediaPlayback = mediaPlaybackBehavior == .allowsInlinePlayback
        }
        return configuration
    }
}

extension WebPage.Configuration: Sendable {}
