// Apple Pay's own advertisements and pass sharing. None can be offered here.
//
// Used by shops that show how to pay later, and by apps that share a pass.
// Uses the program's fallback: that is what an iPhone without Apple Pay shows.
//
// Main parts, in order: the merchandising view, pay later, and sharing a pass.

import Foundation
@preconcurrency import PassKit
import SwiftUI

public struct ApplePayMerchandisingAction: Equatable, RawRepresentable {
    public static var learnMore: ApplePayMerchandisingAction { return Self(rawValue: "learnMore") }

    public init(rawValue: String) { self.rawValue = rawValue }

    public let rawValue: String
}

public struct ApplePayMerchandisingStyle: Equatable, RawRepresentable {
    public static var standard: ApplePayMerchandisingStyle { return Self(rawValue: "standard") }

    public init(rawValue: String) { self.rawValue = rawValue }

    public let rawValue: String
}

public struct ApplePayMerchandisingPartnerConfiguration: Equatable {
    /// Nil stands for every partner.
    private let partners: [String]?

    public static let none = ApplePayMerchandisingPartnerConfiguration(partners: [])

    public static func limited(partnerIdentifiers: [String]) -> ApplePayMerchandisingPartnerConfiguration {
        return ApplePayMerchandisingPartnerConfiguration(partners: partnerIdentifiers)
    }

    public static let all = ApplePayMerchandisingPartnerConfiguration(partners: nil)

    public static func == (
        a: ApplePayMerchandisingPartnerConfiguration, b: ApplePayMerchandisingPartnerConfiguration
    ) -> Bool {
        return a.partners == b.partners
    }
}

@MainActor @preconcurrency public struct ApplePayMerchandisingView<Fallback>: View where Fallback: View {
    private let fallback: Fallback

    nonisolated public init(
        amount: Decimal, currency: Locale.Currency, region: Locale.Region,
        action: ApplePayMerchandisingAction = .learnMore, style: ApplePayMerchandisingStyle = .standard,
        partners: ApplePayMerchandisingPartnerConfiguration = .all,
        @ViewBuilder fallback: () -> Fallback = { EmptyView() }
    ) {
        self.fallback = fallback()
    }

    @MainActor @preconcurrency public var body: some View {
        fallback
    }
}

extension ApplePayMerchandisingView: Sendable {}

// MARK: Pay later

@MainActor @preconcurrency public struct PayLaterView<FallbackView>: View where FallbackView: View {
    private let fallback: FallbackView

    fileprivate nonisolated init(fallback: FallbackView) { self.fallback = fallback }

    /// No amount can be paid later here, so what shows is what the program gave instead.
    @MainActor @preconcurrency public var body: some View {
        fallback
    }
}

extension PayLaterView where FallbackView == EmptyView {
    nonisolated public init(amount: Decimal, currency: Locale.Currency) {
        self.init(fallback: EmptyView())
    }
}

extension PayLaterView: Sendable {}

public struct PayLaterViewAction: Sendable, Equatable {
    private let number: Int

    public static let learnMore = PayLaterViewAction(number: 0)
    public static let calculator = PayLaterViewAction(number: 1)
}

public struct PayLaterViewDisplayStyle: Sendable, Equatable {
    private let number: Int

    public static let standard = PayLaterViewDisplayStyle(number: 0)
    public static let badge = PayLaterViewDisplayStyle(number: 1)
    public static let checkout = PayLaterViewDisplayStyle(number: 2)
    public static let price = PayLaterViewDisplayStyle(number: 3)
}

extension View {
    // Both shape a pay later view that has an offer, which none has here.
    nonisolated public func payLaterViewAction(_ action: PayLaterViewAction) -> some View {
        return self
    }

    nonisolated public func payLaterViewDisplayStyle(_ displayStyle: PayLaterViewDisplayStyle) -> some View {
        return self
    }
}

// MARK: Sharing a pass

@MainActor @preconcurrency public struct AsyncShareablePassConfiguration<Content>: View where Content: View {
    public enum Result: Sendable {
        case success(PKAddShareablePassConfiguration)
        case failure(any Error)
        case loading
    }

    private let content: (Result) -> Content
    @State private var hasFailed = false

    nonisolated public init(
        metadata: [PKShareablePassMetadata], action: PKAddShareablePassConfigurationPrimaryAction,
        @ViewBuilder content: @escaping (AsyncShareablePassConfiguration<Content>.Result) -> Content
    ) {
        self.content = content
    }

    /// Loading first, as on an iPhone, then the failure of a phone with no Wallet to share from.
    @MainActor @preconcurrency public var body: some View {
        content(hasFailed ? .failure(NSError(domain: "PKPassKitErrorDomain", code: 4)) : .loading)
            .onAppear { hasFailed = true }
    }
}

extension AsyncShareablePassConfiguration: Sendable {}
