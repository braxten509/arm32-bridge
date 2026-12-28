// "Sign in with Apple" in SwiftUI: the button, its words and colors, and what a tap tells the program.
//
// Used by programs that import AuthenticationServices beside SwiftUI.
// Uses our `ASAuthorizationAppleIDButton` and `ASAuthorizationController`, which ends as no account allows.
//
// Main parts, in order: the button, its choices, the UIKit button behind it, and the modifier.

@_exported import AuthenticationServices
import SwiftUI
import UIKit

@MainActor @preconcurrency public struct SignInWithAppleButton: View {
    public struct Label {
        let number: Int

        public static let signIn = Label(number: 0)
        public static let `continue` = Label(number: 1)
        public static let signUp = Label(number: 2)
    }

    public struct Style {
        /// `ASAuthorizationAppleIDButtonStyle`: white, outlined white, or black.
        let number: Int

        public static let black = Style(number: 2)
        public static let white = Style(number: 0)
        public static let whiteOutline = Style(number: 1)
    }

    private let label: Label
    private let onRequest: (ASAuthorizationAppleIDRequest) -> Void
    private let onCompletion: (Result<ASAuthorization, any Error>) -> Void
    @Environment(\.signInStyle) private var style

    nonisolated public init(
        _ label: SignInWithAppleButton.Label = .signIn,
        onRequest: @escaping (ASAuthorizationAppleIDRequest) -> Void,
        onCompletion: @escaping (Result<ASAuthorization, any Error>) -> Void
    ) {
        (self.label, self.onRequest, self.onCompletion) = (label, onRequest, onCompletion)
    }

    @MainActor @preconcurrency public var body: some View {
        AppleButton(label: label.number, style: style.number, onRequest: onRequest, onCompletion: onCompletion)
            // A button of UIKit keeps the look it was made with, so another look is another button.
            .id(label.number * 3 + style.number)
    }
}

extension SignInWithAppleButton: Sendable {}

private struct AppleButton: UIViewRepresentable {
    let label: Int
    let style: Int
    let onRequest: (ASAuthorizationAppleIDRequest) -> Void
    let onCompletion: (Result<ASAuthorization, any Error>) -> Void

    @MainActor final class Coordinator: NSObject, ASAuthorizationControllerDelegate {
        var onRequest: ((ASAuthorizationAppleIDRequest) -> Void)?
        var onCompletion: ((Result<ASAuthorization, any Error>) -> Void)?
        private var controller: ASAuthorizationController?

        @objc func tapped() {
            let request = ASAuthorizationAppleIDProvider().createRequest()
            onRequest?(request)
            let controller = ASAuthorizationController(authorizationRequests: [request])
            controller.delegate = self
            self.controller = controller
            controller.performRequests()
        }

        func authorizationController(
            controller: ASAuthorizationController, didCompleteWithAuthorization authorization: ASAuthorization
        ) {
            self.controller = nil
            onCompletion?(.success(authorization))
        }

        func authorizationController(controller: ASAuthorizationController, didCompleteWithError error: any Error) {
            self.controller = nil
            onCompletion?(.failure(error))
        }
    }

    func makeCoordinator() -> Coordinator { return Coordinator() }

    func makeUIView(context: Context) -> ASAuthorizationAppleIDButton {
        let button = ASAuthorizationAppleIDButton(
            authorizationButtonType: ASAuthorizationAppleIDButton.ButtonType(rawValue: label) ?? .signIn,
            authorizationButtonStyle: ASAuthorizationAppleIDButton.Style(rawValue: style) ?? .black)
        button.addTarget(context.coordinator, action: #selector(Coordinator.tapped), for: .touchUpInside)
        return button
    }

    func updateUIView(_ button: ASAuthorizationAppleIDButton, context: Context) {
        (context.coordinator.onRequest, context.coordinator.onCompletion) = (onRequest, onCompletion)
    }

    func sizeThatFits(
        _ proposal: ProposedViewSize, uiView: ASAuthorizationAppleIDButton, context: Context
    ) -> CGSize? {
        return proposal.replacingUnspecifiedDimensions(by: CGSize(width: 260, height: 44))
    }
}

private struct SignInStyleKey: EnvironmentKey {
    static var defaultValue: SignInWithAppleButton.Style { return .black }
}

extension EnvironmentValues {
    var signInStyle: SignInWithAppleButton.Style {
        get { return self[SignInStyleKey.self] }
        set { self[SignInStyleKey.self] = newValue }
    }
}

extension View {
    nonisolated public func signInWithAppleButtonStyle(_ style: SignInWithAppleButton.Style) -> some View {
        return environment(\.signInStyle, style)
    }
}
