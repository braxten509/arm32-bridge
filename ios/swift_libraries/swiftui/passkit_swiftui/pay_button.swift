// The Apple Pay button of SwiftUI. No card can pay on this phone, so a payment never gets a sheet.
//
// Used by programs that import PassKit beside SwiftUI.
// Uses our `PKPaymentButton` and `PKPaymentAuthorizationController`, which shows nothing here.
//
// Main parts, in order: the labels and looks, the phases, the button, paying, and the modifiers.

import Foundation
@_exported @preconcurrency import PassKit
@_exported import SwiftUI
import UIKit

public struct PayWithApplePayButtonLabel: Equatable {
    let type: PKPaymentButtonType

    public static let plain = PayWithApplePayButtonLabel(type: .plain)
    public static let buy = PayWithApplePayButtonLabel(type: .buy)
    public static let addMoney = PayWithApplePayButtonLabel(type: .addMoney)
    public static let book = PayWithApplePayButtonLabel(type: .book)
    public static let checkout = PayWithApplePayButtonLabel(type: .checkout)
    public static let `continue` = PayWithApplePayButtonLabel(type: .continue)
    public static let contribute = PayWithApplePayButtonLabel(type: .contribute)
    public static let donate = PayWithApplePayButtonLabel(type: .donate)
    public static let inStore = PayWithApplePayButtonLabel(type: .inStore)
    public static let order = PayWithApplePayButtonLabel(type: .order)
    public static let reload = PayWithApplePayButtonLabel(type: .reload)
    public static let rent = PayWithApplePayButtonLabel(type: .rent)
    public static let setUp = PayWithApplePayButtonLabel(type: .setUp)
    public static let subscribe = PayWithApplePayButtonLabel(type: .subscribe)
    public static let support = PayWithApplePayButtonLabel(type: .support)
    public static let tip = PayWithApplePayButtonLabel(type: .tip)
    public static let topUp = PayWithApplePayButtonLabel(type: .topUp)
}

public struct PayWithApplePayButtonStyle: Equatable {
    let style: PKPaymentButtonStyle

    public static let white = PayWithApplePayButtonStyle(style: .white)
    public static let whiteOutline = PayWithApplePayButtonStyle(style: .whiteOutline)
    public static let black = PayWithApplePayButtonStyle(style: .black)
    public static let automatic = PayWithApplePayButtonStyle(style: .automatic)
}

public enum PayWithApplePayButtonPaymentAuthorizationPhase {
    case willAuthorize
    case didAuthorize(payment: PKPayment, resultHandler: (PKPaymentAuthorizationResult) -> Void)
    case didFinish
}

/// Asks for the sheet, and tells the program that the payment is over when none comes.
private func pay(
    _ request: PKPaymentRequest, _ tell: @escaping (PayWithApplePayButtonPaymentAuthorizationPhase) -> Void
) {
    let controller = PKPaymentAuthorizationController(paymentRequest: request)
    controller.present { isShown in
        DispatchQueue.main.async {
            withExtendedLifetime(controller) {
                if !isShown { tell(.didFinish) }
            }
        }
    }
}

@MainActor @preconcurrency public struct PayWithApplePayButton<Fallback>: View where Fallback: View {
    private let label: PayWithApplePayButtonLabel
    private let tap: () -> Void
    private let fallback: Fallback?
    @Environment(\.payButtonStyle) private var style

    private nonisolated init(_ label: PayWithApplePayButtonLabel, _ tap: @escaping () -> Void, _ other: Fallback?) {
        (self.label, self.tap, fallback) = (label, tap, other)
    }

    nonisolated public init(
        _ label: PayWithApplePayButtonLabel = .plain, action: @escaping () -> Void,
        @ViewBuilder fallback: () -> Fallback
    ) {
        self.init(label, action, fallback())
    }

    @MainActor @preconcurrency public var body: some View {
        if let fallback, !PKPaymentAuthorizationController.canMakePayments() {
            fallback
        } else {
            BrandedButton(
                make: { [type = label.type, look = style.style] in
                    PKPaymentButton(paymentButtonType: type, paymentButtonStyle: look)
                },
                tap: tap
            )
            .id([label.type.rawValue, style.style.rawValue])
        }
    }
}

extension PayWithApplePayButton where Fallback == EmptyView {
    nonisolated public init(_ label: PayWithApplePayButtonLabel = .plain, action: @escaping () -> Void) {
        self.init(label, action, nil)
    }
}

extension PayWithApplePayButton {
    nonisolated public init(
        _ label: PayWithApplePayButtonLabel = .plain, request: PKPaymentRequest,
        onPaymentAuthorizationChange: @escaping (PayWithApplePayButtonPaymentAuthorizationPhase) -> Void,
        @ViewBuilder fallback: () -> Fallback
    ) {
        self.init(label, { pay(request, onPaymentAuthorizationChange) }, fallback())
    }

    /// The merchant's session is asked for by the sheet, which never comes here.
    nonisolated public init(
        _ label: PayWithApplePayButtonLabel = .plain, request: PKPaymentRequest,
        onPaymentAuthorizationChange: @escaping (PayWithApplePayButtonPaymentAuthorizationPhase) -> Void,
        onMerchantSessionRequested: @escaping () async -> PKPaymentRequestMerchantSessionUpdate,
        @ViewBuilder fallback: () -> Fallback
    ) {
        self.init(label, { pay(request, onPaymentAuthorizationChange) }, fallback())
    }
}

extension PayWithApplePayButton where Fallback == EmptyView {
    nonisolated public init(
        _ label: PayWithApplePayButtonLabel = .plain, request: PKPaymentRequest,
        onPaymentAuthorizationChange: @escaping (PayWithApplePayButtonPaymentAuthorizationPhase) -> Void
    ) {
        self.init(label, { pay(request, onPaymentAuthorizationChange) }, nil)
    }

    nonisolated public init(
        _ label: PayWithApplePayButtonLabel = .plain, request: PKPaymentRequest,
        onPaymentAuthorizationChange: @escaping (PayWithApplePayButtonPaymentAuthorizationPhase) -> Void,
        onMerchantSessionRequested: @escaping () async -> PKPaymentRequestMerchantSessionUpdate
    ) {
        self.init(label, { pay(request, onPaymentAuthorizationChange) }, nil)
    }
}

extension PayWithApplePayButton: Sendable {}

private struct PayButtonStyleKey: EnvironmentKey {
    static var defaultValue: PayWithApplePayButtonStyle { return .automatic }
}

extension EnvironmentValues {
    var payButtonStyle: PayWithApplePayButtonStyle {
        get { return self[PayButtonStyleKey.self] }
        set { self[PayButtonStyleKey.self] = newValue }
    }
}

extension View {
    nonisolated public func payWithApplePayButtonStyle(_ style: PayWithApplePayButtonStyle) -> some View {
        return environment(\.payButtonStyle, style)
    }

    /// No card is on this phone, so the button never shows one's picture.
    nonisolated public func payWithApplePayButtonDisableCardArt() -> some View {
        return self
    }

    // The four changes below are made on the payment sheet, which never comes here, so they are never due.
    nonisolated public func onApplePayPaymentMethodChange(
        perform action: @escaping (PKPaymentMethod) async -> PKPaymentRequestPaymentMethodUpdate
    ) -> some View {
        return self
    }

    nonisolated public func onApplePayShippingContactChange(
        perform action: @escaping (PKContact) async -> PKPaymentRequestShippingContactUpdate
    ) -> some View {
        return self
    }

    nonisolated public func onApplePayShippingMethodChange(
        perform action: @escaping (PKShippingMethod) async -> PKPaymentRequestShippingMethodUpdate
    ) -> some View {
        return self
    }

    nonisolated public func onApplePayCouponCodeChange(
        perform action: @escaping (String) async -> PKPaymentRequestCouponCodeUpdate
    ) -> some View {
        return self
    }
}
