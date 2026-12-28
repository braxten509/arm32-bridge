// "Verify with Wallet" in SwiftUI. No identity document is on this phone, so a request fails.
//
// Used by programs that check a person's age or identity.
// Uses our `PKIdentityButton`.
//
// Main parts, in order: the button and its inits, then its labels and looks.

import Foundation
@preconcurrency import PassKit
import SwiftUI
import UIKit

/// `PKIdentityErrorNotSupported`, told on the next turn.
private func refuse(_ tell: @escaping (Result<PKIdentityDocument, any Error>) -> Void) {
    DispatchQueue.main.async { tell(.failure(NSError(domain: "PKIdentityErrorDomain", code: 1))) }
}

@MainActor @preconcurrency public struct VerifyIdentityWithWalletButton<Fallback>: View where Fallback: View {
    private let label: VerifyIdentityWithWalletButtonLabel
    private let tap: () -> Void
    private let fallback: Fallback?
    @Environment(\.identityStyle) private var style

    private nonisolated init(
        _ label: VerifyIdentityWithWalletButtonLabel, _ tap: @escaping () -> Void, _ fallback: Fallback?
    ) {
        (self.label, self.tap, self.fallback) = (label, tap, fallback)
    }

    @MainActor @preconcurrency public var body: some View {
        // A program that gave something else to show gets that: this phone cannot verify anyone.
        if let fallback {
            fallback
        } else {
            BrandedButton(
                make: { [label = label.label, outlined = style.isOutlined] in
                    PKIdentityButton(label: label, style: outlined ? .blackOutline : .black)
                },
                tap: tap
            )
            .id([label.label.rawValue, style.isOutlined ? 1 : 0])
        }
    }
}

extension VerifyIdentityWithWalletButton {
    nonisolated public init(
        _ label: VerifyIdentityWithWalletButtonLabel = .verifyIdentity, request: PKIdentityRequest,
        onCompletion: @escaping (Result<PKIdentityDocument, any Error>) -> Void,
        @ViewBuilder fallback: () -> Fallback
    ) {
        self.init(label, { refuse(onCompletion) }, fallback())
    }
}

extension VerifyIdentityWithWalletButton where Fallback == EmptyView {
    nonisolated public init(
        _ label: VerifyIdentityWithWalletButtonLabel = .verifyIdentity, action: @escaping () -> Void
    ) {
        self.init(label, action, nil)
    }

    nonisolated public init(
        _ label: VerifyIdentityWithWalletButtonLabel = .verifyIdentity, request: PKIdentityRequest,
        onCompletion: @escaping (Result<PKIdentityDocument, any Error>) -> Void
    ) {
        self.init(label, { refuse(onCompletion) }, nil)
    }
}

extension VerifyIdentityWithWalletButton: Sendable {}

public struct VerifyIdentityWithWalletButtonLabel {
    let label: PKIdentityButton.Label

    public static let verifyIdentity = VerifyIdentityWithWalletButtonLabel(label: .verifyIdentity)
    public static let `continue` = VerifyIdentityWithWalletButtonLabel(label: .continue)
    public static let verify = VerifyIdentityWithWalletButtonLabel(label: .verify)
    public static let verifyAge = VerifyIdentityWithWalletButtonLabel(label: .verifyAge)
}

public struct VerifyIdentityWithWalletButtonStyle {
    let isOutlined: Bool

    public static let black = VerifyIdentityWithWalletButtonStyle(isOutlined: false)
    public static let blackOutline = VerifyIdentityWithWalletButtonStyle(isOutlined: true)

    /// Apps built when `blackOutline` could be set still name this; setting it changes nothing.
    @_silgen_name("$s16_PassKit_SwiftUI35VerifyIdentityWithWalletButtonStyleV12blackOutlineACvsZ")
    @usableFromInline internal static func _setVerifyIdentityWithWalletButtonStyleBlackOutline(
        _ blackOutline: VerifyIdentityWithWalletButtonStyle
    ) {}
}

private struct IdentityStyleKey: EnvironmentKey {
    static var defaultValue: VerifyIdentityWithWalletButtonStyle { return .black }
}

extension EnvironmentValues {
    var identityStyle: VerifyIdentityWithWalletButtonStyle {
        get { return self[IdentityStyleKey.self] }
        set { self[IdentityStyleKey.self] = newValue }
    }
}

extension View {
    nonisolated public func verifyIdentityWithWalletButtonStyle(
        _ style: VerifyIdentityWithWalletButtonStyle
    ) -> some View {
        return environment(\.identityStyle, style)
    }
}
