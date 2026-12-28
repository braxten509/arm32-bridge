// "Add to Apple Wallet" in SwiftUI. There is no Wallet on this phone, so nothing is ever added.
//
// Used by programs that offer a ticket, a card or a car key.
// Uses our `PKAddPassButton` and the Wallet's own answers to whether passes can be added.
//
// Main parts, in order: what is offered, the button and its inits, and its looks and values.

import Foundation
@preconcurrency import PassKit
import SwiftUI
import UIKit

/// What kind of thing a button would add, for the question whether this phone can.
private enum Offered {
    case pass
    case paymentPass
    case securedPass
}

private func unavailable() -> NSError {
    return NSError(domain: "PKAddSecureElementPassErrorDomain", code: 2)
}

/// Tells the program on the next turn that nothing was added.
private func tellLater(_ tell: @escaping () -> Void) {
    DispatchQueue.main.async { tell() }
}

@MainActor @preconcurrency public struct AddPassToWalletButton<Fallback>: View where Fallback: View {
    private let offered: Offered
    private let tap: () -> Void
    private let fallback: Fallback?
    @Environment(\.addPassStyle) private var style

    private nonisolated init(_ offered: Offered, _ tap: @escaping () -> Void, _ fallback: Fallback?) {
        (self.offered, self.tap, self.fallback) = (offered, tap, fallback)
    }

    @MainActor @preconcurrency public var body: some View {
        if let fallback, !canAdd {
            fallback
        } else {
            BrandedButton(
                make: { [outlined = style.isOutlined] in
                    PKAddPassButton(addPassButtonStyle: outlined ? .blackOutline : .black)
                },
                tap: tap
            )
            .id(style.isOutlined)
        }
    }

    private var canAdd: Bool {
        switch offered {
        case .pass: return PKAddPassesViewController.canAddPasses()
        case .paymentPass: return PKAddPaymentPassViewController.canAddPaymentPass()
        case .securedPass: return false
        }
    }
}

extension AddPassToWalletButton where Fallback == EmptyView {
    nonisolated public init(action: @escaping () -> Void) {
        self.init(.pass, action, nil)
    }
}

extension AddPassToWalletButton {
    nonisolated public init(
        _ passes: [PKPass], onCompletion: @escaping (_ didAdd: Bool) -> Void, @ViewBuilder fallback: () -> Fallback
    ) {
        self.init(.pass, { tellLater { onCompletion(false) } }, fallback())
    }

    nonisolated public init(
        carKeyPassword: String, supportedRadioTechnologies: PKRadioTechnology, issuerIdentifier: String,
        onCompletion: @escaping (Result<PKSecureElementPass, any Error>) -> Void,
        @ViewBuilder fallback: () -> Fallback
    ) {
        self.init(.securedPass, { tellLater { onCompletion(.failure(unavailable())) } }, fallback())
    }

    nonisolated public init(
        _ configuration: PKAddSecureElementPassConfiguration,
        onCompletion: @escaping (Result<[PKSecureElementPass], any Error>) -> Void,
        @ViewBuilder fallback: () -> Fallback
    ) {
        self.init(.securedPass, { tellLater { onCompletion(.failure(unavailable())) } }, fallback())
    }

    nonisolated public init(
        _ configuration: PKAddPaymentPassRequestConfiguration,
        onRequest: @escaping (AddPassToWalletButtonResponse) async -> PKAddPaymentPassRequest,
        onCompletion: @escaping (Result<PKSecureElementPass, any Error>) -> Void,
        @ViewBuilder fallback: () -> Fallback
    ) {
        self.init(.paymentPass, { tellLater { onCompletion(.failure(unavailable())) } }, fallback())
    }

    nonisolated public init(
        _ encryptionScheme: PKEncryptionScheme, cardholderName: String,
        passStyle: PKAddPaymentPassStyle = .payment, primaryAccountSuffix: String? = nil,
        cardDetails: [PKLabeledValue]? = nil, description: String? = nil,
        filters: [AddPassToWalletButtonFilter] = [],
        onRequest: @escaping (AddPassToWalletButtonResponse) async -> PKAddPaymentPassRequest,
        onCompletion: @escaping (Result<PKSecureElementPass, any Error>) -> Void,
        @ViewBuilder fallback: () -> Fallback
    ) {
        self.init(.paymentPass, { tellLater { onCompletion(.failure(unavailable())) } }, fallback())
    }

    nonisolated public init(
        _ encryptionScheme: PKEncryptionScheme, primaryAccountSuffix: String,
        passStyle: PKAddPaymentPassStyle = .payment, cardDetails: [PKLabeledValue]? = nil,
        description: String? = nil, filters: [AddPassToWalletButtonFilter] = [],
        onRequest: @escaping (AddPassToWalletButtonResponse) async -> PKAddPaymentPassRequest,
        onCompletion: @escaping (Result<PKSecureElementPass, any Error>) -> Void,
        @ViewBuilder fallback: () -> Fallback
    ) {
        self.init(.paymentPass, { tellLater { onCompletion(.failure(unavailable())) } }, fallback())
    }
}

extension AddPassToWalletButton where Fallback == EmptyView {
    nonisolated public init(_ passes: [PKPass], onCompletion: @escaping (_ didAdd: Bool) -> Void) {
        self.init(.pass, { tellLater { onCompletion(false) } }, nil)
    }

    nonisolated public init(
        carKeyPassword: String, supportedRadioTechnologies: PKRadioTechnology, issuerIdentifier: String,
        onCompletion: @escaping (Result<PKSecureElementPass, any Error>) -> Void
    ) {
        self.init(.securedPass, { tellLater { onCompletion(.failure(unavailable())) } }, nil)
    }

    nonisolated public init(
        _ configuration: PKAddSecureElementPassConfiguration,
        onCompletion: @escaping (Result<[PKSecureElementPass], any Error>) -> Void
    ) {
        self.init(.securedPass, { tellLater { onCompletion(.failure(unavailable())) } }, nil)
    }

    @MainActor @preconcurrency public init(
        _ configuration: PKAddPaymentPassRequestConfiguration,
        onRequest: @escaping (AddPassToWalletButtonResponse) async -> PKAddPaymentPassRequest,
        onCompletion: @escaping (Result<PKSecureElementPass, any Error>) -> Void
    ) {
        self.init(.paymentPass, { tellLater { onCompletion(.failure(unavailable())) } }, nil)
    }

    nonisolated public init(
        _ encryptionScheme: PKEncryptionScheme, cardholderName: String,
        passStyle: PKAddPaymentPassStyle = .payment, primaryAccountSuffix: String? = nil,
        cardDetails: [PKLabeledValue]? = nil, description: String? = nil,
        filters: [AddPassToWalletButtonFilter] = [],
        onRequest: @escaping (AddPassToWalletButtonResponse) async -> PKAddPaymentPassRequest,
        onCompletion: @escaping (Result<PKSecureElementPass, any Error>) -> Void
    ) {
        self.init(.paymentPass, { tellLater { onCompletion(.failure(unavailable())) } }, nil)
    }

    nonisolated public init(
        _ encryptionScheme: PKEncryptionScheme, primaryAccountSuffix: String,
        passStyle: PKAddPaymentPassStyle = .payment, cardDetails: [PKLabeledValue]? = nil,
        description: String? = nil, filters: [AddPassToWalletButtonFilter] = [],
        onRequest: @escaping (AddPassToWalletButtonResponse) async -> PKAddPaymentPassRequest,
        onCompletion: @escaping (Result<PKSecureElementPass, any Error>) -> Void
    ) {
        self.init(.paymentPass, { tellLater { onCompletion(.failure(unavailable())) } }, nil)
    }
}

extension AddPassToWalletButton: Sendable {}

public struct AddPassToWalletButtonStyle {
    let isOutlined: Bool

    public static let black = AddPassToWalletButtonStyle(isOutlined: false)
    public static let blackOutline = AddPassToWalletButtonStyle(isOutlined: true)
}

/// What the Wallet would hand the program to sign; it is never asked for here.
public struct AddPassToWalletButtonResponse {
    public var certificates: [Data]
    public var nonce: Data
    public var nonceSignature: Data
}

public struct AddPassToWalletButtonFilter {
    /// Which cards the sheet would offer, by what the program named.
    private let wanted: String

    public static func paymentNetwork(_ paymentNetwork: PKPaymentNetwork) -> AddPassToWalletButtonFilter {
        return AddPassToWalletButtonFilter(wanted: paymentNetwork.rawValue)
    }

    public static func productIdentifier(_ productIdentifier: String) -> AddPassToWalletButtonFilter {
        return AddPassToWalletButtonFilter(wanted: productIdentifier)
    }

    public static func primaryAccountIdentifier(_ primaryAccountIdentifier: String) -> AddPassToWalletButtonFilter {
        return AddPassToWalletButtonFilter(wanted: primaryAccountIdentifier)
    }
}

private struct AddPassStyleKey: EnvironmentKey {
    static var defaultValue: AddPassToWalletButtonStyle { return .black }
}

extension EnvironmentValues {
    var addPassStyle: AddPassToWalletButtonStyle {
        get { return self[AddPassStyleKey.self] }
        set { self[AddPassStyleKey.self] = newValue }
    }
}

extension View {
    nonisolated public func addPassToWalletButtonStyle(_ style: AddPassToWalletButtonStyle) -> some View {
        return environment(\.addPassStyle, style)
    }
}
