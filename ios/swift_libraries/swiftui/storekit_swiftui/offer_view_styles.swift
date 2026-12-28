// How a subscription offer card looks.
//
// Used by `SubscriptionOfferView` and by programs that write a style.
// Uses the shop's settings.
//
// Main parts, in order: the protocol, the configuration, the built-in styles and the modifiers.

import Foundation
import StoreKit
import SwiftUI

@MainActor public protocol SubscriptionOfferViewStyle {
    typealias Configuration = SubscriptionOfferViewStyleConfiguration
    associatedtype Body: View
    @ViewBuilder @MainActor func makeBody(configuration: Self.Configuration) -> Self.Body
}

public struct SubscriptionOfferViewStyleConfiguration {
    @MainActor @preconcurrency public struct Icon: View {
        let content: AnyView?

        @MainActor @preconcurrency public var body: some View { content }
    }

    public let activeOffer: Product.SubscriptionOffer?
    public let icon: SubscriptionOfferViewStyleConfiguration.Icon
    public let state: Product.CollectionTaskState

    public var subscriptionGroupDisplayName: String {
        return visibleSubscription?.subscription?.groupDisplayName ?? ""
    }

    public let subscriptionStatus: [Product.SubscriptionInfo.Status]

    public var subscriptions: [Product]? { return state.products }

    public var visibleSubscription: Product?
    let settings: ShopSettings

    public func subscribe() {
        if let visibleSubscription { subscribePlan(visibleSubscription, settings) }
    }

    public func displayDetails() {
        guard let action = settings.offerDetailAction else { return }
        DispatchQueue.main.async { action() }
    }
}

extension SubscriptionOfferViewStyleConfiguration.Icon: Sendable {}

/// The built-in card.
private struct OfferCard: View {
    let configuration: SubscriptionOfferViewStyleConfiguration
    let isCompact: Bool

    var body: some View {
        HStack(spacing: 12) {
            if configuration.icon.content != nil {
                configuration.icon.frame(width: isCompact ? 36 : 56, height: isCompact ? 36 : 56)
            }
            VStack(alignment: .leading, spacing: 4) {
                if let subscription = configuration.visibleSubscription {
                    Text(subscription.displayName).font(.headline)
                    if !isCompact { Text(subscription.description).font(.subheadline).foregroundStyle(.secondary) }
                } else {
                    Text("Subscription Unavailable").font(.headline).foregroundStyle(.secondary)
                }
                if configuration.settings.offerDetailAction != nil
                    && configuration.settings.offerButtonVisibility != .hidden {
                    Button("See Details") { configuration.displayDetails() }.font(.footnote)
                }
            }
            Spacer(minLength: 8)
            if let subscription = configuration.visibleSubscription {
                Button(subscription.displayPrice) { configuration.subscribe() }.buttonStyle(.borderedProminent)
            }
        }
        .padding(12)
        .background { RoundedRectangle(cornerRadius: 16).fill(Color.secondary.opacity(0.12)) }
    }
}

@MainActor public struct AutomaticSubscriptionOfferViewStyle: Sendable, SubscriptionOfferViewStyle {
    nonisolated public init() {}

    @MainActor public func makeBody(configuration: Configuration) -> some View {
        OfferCard(configuration: configuration, isCompact: false)
    }
}

@MainActor public struct CompactSubscriptionOfferViewStyle: Sendable, SubscriptionOfferViewStyle {
    nonisolated public init() {}

    @MainActor public func makeBody(configuration: Configuration) -> some View {
        OfferCard(configuration: configuration, isCompact: true)
    }
}

extension SubscriptionOfferViewStyle where Self == AutomaticSubscriptionOfferViewStyle {
    nonisolated public static var automatic: AutomaticSubscriptionOfferViewStyle {
        return AutomaticSubscriptionOfferViewStyle()
    }
}

extension SubscriptionOfferViewStyle where Self == CompactSubscriptionOfferViewStyle {
    nonisolated public static var compact: CompactSubscriptionOfferViewStyle {
        return CompactSubscriptionOfferViewStyle()
    }
}

/// Draws an offer with the style set, or the automatic one.
struct StyledOffer: View {
    let configuration: SubscriptionOfferViewStyleConfiguration
    @Environment(\.shop) private var shop

    var body: some View {
        if let style = shop.offerStyle as? any SubscriptionOfferViewStyle {
            draw(style)
        } else {
            draw(AutomaticSubscriptionOfferViewStyle())
        }
    }

    private func draw<Style: SubscriptionOfferViewStyle>(_ style: Style) -> AnyView {
        return AnyView(style.makeBody(configuration: configuration))
    }
}

extension View {
    nonisolated public func subscriptionOfferViewStyle(_ style: some SubscriptionOfferViewStyle) -> some View {
        return shopSetting { $0.offerStyle = style }
    }

    nonisolated public func subscriptionOfferViewButtonVisibility(
        _ visibility: Visibility, for buttonKinds: SubscriptionOfferViewButtonKind...
    ) -> some View {
        let applies = !buttonKinds.isEmpty
        return shopSetting { if applies { $0.offerButtonVisibility = visibility } }
    }

    nonisolated public func subscriptionOfferViewDetailAction(_ action: (() -> ())?) -> some View {
        return shopSetting { $0.offerDetailAction = action }
    }
}
