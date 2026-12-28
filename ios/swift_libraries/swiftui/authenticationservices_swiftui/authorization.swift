// Signing in from SwiftUI with `await`: passwords, passkeys, Apple accounts and web sign-ins.
//
// Used by programs through the environment's `authorizationController` and `webAuthenticationSession`.
// Uses our `ASAuthorizationController` and `ASWebAuthenticationSession`; nothing to sign in with is
// on this phone, so both end as they end them.
//
// An AutoFill-assisted asking waits, as on an iPhone, until the player picks a passkey. Nothing here
// offers one, so it ends as canceled: when its task is canceled, when a newer asking starts, or when
// the screen it was started on is taken away.
//
// Main parts, in order: the answer's kinds, asking and what ends a waiting one, the controller, and the
// web sign-in.

import Foundation
import SwiftUI
import UIKit

public enum ASAuthorizationResult {
    case password(ASPasswordCredential)
    case appleID(ASAuthorizationAppleIDCredential)
    case passkeyAssertion(ASAuthorizationPlatformPublicKeyCredentialAssertion)
    case passkeyRegistration(ASAuthorizationPlatformPublicKeyCredentialRegistration)
    case securityKeyAssertion(ASAuthorizationSecurityKeyPublicKeyCredentialAssertion)
    case securityKeyRegistration(ASAuthorizationSecurityKeyPublicKeyCredentialRegistration)
    case passkeyAccountCreation(ASAuthorizationAccountCreationPlatformPublicKeyCredential)
}

extension ASAuthorizationResult: Sendable {}

extension ASAuthorizationResult {
    fileprivate init(_ authorization: ASAuthorization) throws {
        let credential: Any = authorization.credential
        if let password = credential as? ASPasswordCredential {
            self = .password(password)
        } else if let account = credential as? ASAuthorizationAppleIDCredential {
            self = .appleID(account)
        } else if let answer = credential as? ASAuthorizationPlatformPublicKeyCredentialAssertion {
            self = .passkeyAssertion(answer)
        } else if let made = credential as? ASAuthorizationPlatformPublicKeyCredentialRegistration {
            self = .passkeyRegistration(made)
        } else if let answer = credential as? ASAuthorizationSecurityKeyPublicKeyCredentialAssertion {
            self = .securityKeyAssertion(answer)
        } else if let made = credential as? ASAuthorizationSecurityKeyPublicKeyCredentialRegistration {
            self = .securityKeyRegistration(made)
        } else {
            throw ASAuthorizationError(.unknown)
        }
    }
}

/// One asking, from the request to the delegate's answer.
@MainActor private final class Asking: NSObject, ASAuthorizationControllerDelegate {
    // The AutoFill-assisted asking that still waits for a pick.
    private static weak var assisted: Asking?

    private let controller: ASAuthorizationController
    private var waiting: CheckedContinuation<ASAuthorizationResult, any Error>?
    private var screen: ScreenWatch?

    init(_ requests: [ASAuthorizationRequest]) {
        controller = ASAuthorizationController(authorizationRequests: requests)
        super.init()
        controller.delegate = self
    }

    func ask(
        isAssisted: Bool = false, _ start: (ASAuthorizationController) -> Void
    ) async throws -> ASAuthorizationResult {
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                waiting = continuation
                Asking.assisted?.controller.cancel()
                if isAssisted {
                    Asking.assisted = self
                    screen = ScreenWatch.onFrontScreen { [controller = self.controller] in controller.cancel() }
                }
                start(controller)
                if Task.isCancelled { controller.cancel() }
            }
        } onCancel: {
            Task { @MainActor in self.controller.cancel() }
        }
    }

    // The one place an asking is answered, so that it is answered once.
    private func finish(_ result: Result<ASAuthorizationResult, any Error>) {
        guard let waiting else { return }
        self.waiting = nil
        screen?.stop()
        screen = nil
        if Asking.assisted === self { Asking.assisted = nil }
        waiting.resume(with: result)
    }

    func authorizationController(
        controller: ASAuthorizationController, didCompleteWithAuthorization authorization: ASAuthorization
    ) {
        finish(Result { try ASAuthorizationResult(authorization) })
    }

    func authorizationController(controller: ASAuthorizationController, didCompleteWithError error: any Error) {
        finish(.failure(error))
    }
}

/// An unseen view on the front screen, which tells when that screen is popped, dismissed or replaced.
@MainActor private final class ScreenWatch: UIView {
    private weak var screen: UIViewController?
    private var whenGone: (() -> Void)?
    private var wasShown = false

    static func onFrontScreen(_ whenGone: @escaping () -> Void) -> ScreenWatch? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let window = scenes.flatMap { $0.windows }.first { $0.isKeyWindow }
        guard var front = window?.rootViewController else { return nil }
        while let next = shown(over: front) { front = next }
        let watch = ScreenWatch(frame: .zero)
        (watch.screen, watch.whenGone, watch.isHidden) = (front, whenGone, true)
        front.view.addSubview(watch)
        return watch
    }

    private static func shown(over screen: UIViewController) -> UIViewController? {
        if let over = screen.presentedViewController, !(over is UIAlertController) { return over }
        if let stack = screen as? UINavigationController { return stack.topViewController }
        return (screen as? UITabBarController)?.selectedViewController
    }

    func stop() {
        whenGone = nil
        removeFromSuperview()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil {
            wasShown = true
        } else if wasShown {
            // Looked at once the change is over: a screen only covered by another is still there.
            DispatchQueue.main.async { self.endIfGone() }
        }
    }

    private func endIfGone() {
        guard window == nil, let screen, screen.parent == nil, screen.presentedViewController == nil else { return }
        whenGone?()
        whenGone = nil
    }
}

@MainActor public struct AuthorizationController {
    nonisolated init() {}

    @MainActor public func performRequests(
        _ requests: [ASAuthorizationRequest]
    ) async throws -> ASAuthorizationResult {
        return try await Asking(requests).ask { $0.performRequests() }
    }

    @MainActor public func performRequest(_ request: ASAuthorizationRequest) async throws -> ASAuthorizationResult {
        return try await performRequests([request])
    }

    @MainActor public func performRequests(
        _ requests: [ASAuthorizationRequest], options: ASAuthorizationController.RequestOptions
    ) async throws -> ASAuthorizationResult {
        return try await Asking(requests).ask { $0.performRequests(options: options) }
    }

    @MainActor public func performRequest(
        _ request: ASAuthorizationRequest, options: ASAuthorizationController.RequestOptions
    ) async throws -> ASAuthorizationResult {
        return try await performRequests([request], options: options)
    }

    @MainActor public func performAutoFillAssistedRequests(
        _ requests: [ASAuthorizationRequest]
    ) async throws -> ASAuthorizationResult {
        return try await Asking(requests).ask(isAssisted: true) { $0.performAutoFillAssistedRequests() }
    }

    @MainActor public func performAutoFillAssistedRequest(
        _ request: ASAuthorizationRequest
    ) async throws -> ASAuthorizationResult {
        return try await performAutoFillAssistedRequests([request])
    }
}

extension AuthorizationController: Sendable {}

// MARK: The web sign-in

/// Starts a session and resumes `waiting` when it ends. A plain function, as the block is made here.
@MainActor private func start(
    _ session: inout ASWebAuthenticationSession?, _ url: URL, _ scheme: String,
    _ isEphemeral: Bool, _ waiting: CheckedContinuation<URL, any Error>
) {
    let made = ASWebAuthenticationSession(url: url, callbackURLScheme: scheme) { address, error in
        finish(waiting, address, error)
    }
    made.prefersEphemeralWebBrowserSession = isEphemeral
    session = made
    _ = made.start()
}

@MainActor private func start(
    _ session: inout ASWebAuthenticationSession?, _ url: URL, _ callback: ASWebAuthenticationSession.Callback,
    _ headers: [String: String], _ isEphemeral: Bool, _ waiting: CheckedContinuation<URL, any Error>
) {
    let made = ASWebAuthenticationSession(url: url, callback: callback) { address, error in
        finish(waiting, address, error)
    }
    made.additionalHeaderFields = headers
    made.prefersEphemeralWebBrowserSession = isEphemeral
    session = made
    _ = made.start()
}

private func finish(_ waiting: CheckedContinuation<URL, any Error>, _ address: URL?, _ error: (any Error)?) {
    if let address {
        waiting.resume(returning: address)
    } else {
        waiting.resume(throwing: error ?? ASWebAuthenticationSessionError(.canceledLogin))
    }
}

@MainActor public struct WebAuthenticationSession {
    public struct BrowserSession: Sendable {
        let isEphemeral: Bool

        public static var ephemeral: BrowserSession { return BrowserSession(isEphemeral: true) }
        public static var shared: BrowserSession { return BrowserSession(isEphemeral: false) }
    }

    nonisolated init() {}

    @MainActor public func authenticate(
        using url: URL, callbackURLScheme: String, preferredBrowserSession: BrowserSession? = nil
    ) async throws -> URL {
        var session: ASWebAuthenticationSession?
        defer { session = nil }
        let isEphemeral = preferredBrowserSession?.isEphemeral ?? false
        return try await withCheckedThrowingContinuation { waiting in
            start(&session, url, callbackURLScheme, isEphemeral, waiting)
        }
    }

    @MainActor public func authenticate(
        using url: URL, callback: ASWebAuthenticationSession.Callback,
        preferredBrowserSession: BrowserSession? = nil, additionalHeaderFields: [String: String]
    ) async throws -> URL {
        var session: ASWebAuthenticationSession?
        defer { session = nil }
        let isEphemeral = preferredBrowserSession?.isEphemeral ?? false
        return try await withCheckedThrowingContinuation { waiting in
            start(&session, url, callback, additionalHeaderFields, isEphemeral, waiting)
        }
    }

    // The bundle named is for the network privacy report, which nothing here keeps.
    @MainActor public func authenticate(
        using url: URL, callback: ASWebAuthenticationSession.Callback, preferredBrowserSession: BrowserSession?,
        additionalHeaderFields: [String: String], networkAttributionApplicationBundleIdentifier: String?
    ) async throws -> URL {
        return try await authenticate(
            using: url, callback: callback, preferredBrowserSession: preferredBrowserSession,
            additionalHeaderFields: additionalHeaderFields)
    }
}

extension WebAuthenticationSession: Sendable {}

extension EnvironmentValues {
    public var authorizationController: AuthorizationController { return AuthorizationController() }
    public var webAuthenticationSession: WebAuthenticationSession { return WebAuthenticationSession() }
}
