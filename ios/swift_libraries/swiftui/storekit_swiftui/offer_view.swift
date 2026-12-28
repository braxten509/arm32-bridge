// `SubscriptionOfferView`: one subscription shown with its offer, as a card.
//
// Used by programs that advertise a subscription.
// Uses the shop's answer and the styles of `offer_view_styles.swift`.
//
// Main parts, in order: the button kind, the view and its initializers, and asking the shop.

import Foundation
import StoreKit
import SwiftUI

public struct SubscriptionOfferViewButtonKind {
    public static var detailLink: SubscriptionOfferViewButtonKind { return SubscriptionOfferViewButtonKind() }
}

/// Which subscription an offer view is about.
enum OfferSource {
    case id(Product.ID)
    case product(Product)
    case group(String)
    case given(SubscriptionOfferViewStyleConfiguration)
}

@MainActor @preconcurrency
public struct SubscriptionOfferView<Icon, PlaceholderIcon>: View where Icon: View, PlaceholderIcon: View {
    private let source: OfferSource
    private let icon: ((ProductIconPhase) -> AnyView)?
    private let placeholder: AnyView?

    private nonisolated init(source: OfferSource, icon: ((ProductIconPhase) -> AnyView)?, placeholder: AnyView?) {
        (self.source, self.icon, self.placeholder) = (source, icon, placeholder)
    }

    nonisolated public init(
        id subscriptionID: Product.ID, @ViewBuilder icon: @escaping (ProductIconPhase) -> Icon,
        @ViewBuilder placeholderIcon: () -> PlaceholderIcon
    ) {
        self.init(source: .id(subscriptionID), icon: { AnyView(icon($0)) }, placeholder: AnyView(placeholderIcon()))
    }

    nonisolated public init(
        id subscriptionID: Product.ID, prefersPromotionalIcon: Bool = false, @ViewBuilder icon: () -> Icon,
        @ViewBuilder placeholderIcon: () -> PlaceholderIcon
    ) {
        let made = AnyView(icon())
        self.init(source: .id(subscriptionID), icon: { _ in made }, placeholder: AnyView(placeholderIcon()))
    }

    nonisolated public init(
        id subscriptionID: Product.ID, prefersPromotionalIcon: Bool = false, @ViewBuilder icon: () -> Icon
    ) where PlaceholderIcon == AutomaticProductPlaceholderIcon {
        let made = AnyView(icon())
        self.init(
            source: .id(subscriptionID), icon: { _ in made },
            placeholder: AnyView(AutomaticProductPlaceholderIcon()))
    }

    nonisolated public init(id subscriptionID: Product.ID, prefersPromotionalIcon: Bool = false)
    where Icon == EmptyView, PlaceholderIcon == EmptyView {
        self.init(source: .id(subscriptionID), icon: nil, placeholder: nil)
    }

    nonisolated public init(_ subscription: Product, @ViewBuilder icon: @escaping (ProductIconPhase) -> Icon)
    where PlaceholderIcon == EmptyView {
        self.init(source: .product(subscription), icon: { AnyView(icon($0)) }, placeholder: nil)
    }

    nonisolated public init(
        _ subscription: Product, prefersPromotionalIcon: Bool = false, @ViewBuilder icon: () -> Icon
    ) where PlaceholderIcon == EmptyView {
        let made = AnyView(icon())
        self.init(source: .product(subscription), icon: { _ in made }, placeholder: nil)
    }

    nonisolated public init(_ subscription: Product, prefersPromotionalIcon: Bool = true)
    where Icon == EmptyView, PlaceholderIcon == EmptyView {
        self.init(source: .product(subscription), icon: nil, placeholder: nil)
    }

    nonisolated public init(_ configuration: SubscriptionOfferViewStyleConfiguration)
    where Icon == SubscriptionOfferViewStyleConfiguration.Icon,
          PlaceholderIcon == SubscriptionOfferViewStyleConfiguration.Icon {
        self.init(source: .given(configuration), icon: nil, placeholder: nil)
    }

    nonisolated public init(
        groupID: String, visibleRelationship: Product.SubscriptionRelationship, @ViewBuilder icon: () -> Icon,
        @ViewBuilder placeholderIcon: () -> PlaceholderIcon
    ) {
        let made = AnyView(icon())
        self.init(source: .group(groupID), icon: { _ in made }, placeholder: AnyView(placeholderIcon()))
    }

    nonisolated public init(
        groupID: String, visibleRelationship: Product.SubscriptionRelationship, @ViewBuilder icon: () -> Icon
    ) where PlaceholderIcon == AutomaticProductPlaceholderIcon {
        let made = AnyView(icon())
        self.init(
            source: .group(groupID), icon: { _ in made }, placeholder: AnyView(AutomaticProductPlaceholderIcon()))
    }

    nonisolated public init(groupID: String, visibleRelationship: Product.SubscriptionRelationship)
    where Icon == EmptyView, PlaceholderIcon == EmptyView {
        self.init(source: .group(groupID), icon: nil, placeholder: nil)
    }

    nonisolated public init(
        groupID: String, visibleRelationship: Product.SubscriptionRelationship, useAppIcon: Bool
    ) where Icon == EmptyView, PlaceholderIcon == EmptyView {
        self.init(source: .group(groupID), icon: nil, placeholder: nil)
    }

    @MainActor @preconcurrency public var body: some View {
        if case .given(let configuration) = source {
            StyledOffer(configuration: configuration)
        } else {
            LoadedOffer(source: source, icon: icon, placeholder: placeholder)
        }
    }
}

extension SubscriptionOfferView: Sendable {}

private struct LoadedOffer: View {
    let source: OfferSource
    let icon: ((ProductIconPhase) -> AnyView)?
    let placeholder: AnyView?
    @State private var answer: Product.CollectionTaskState = .loading
    @Environment(\.shop) private var shop

    var body: some View {
        StyledOffer(configuration: configuration)
            .task { @MainActor in
                switch source {
                case .id(let id): answer = await askShop(forAll: [id])
                case .product(let product): answer = .success([product], unavailable: [])
                default: answer = .success([], unavailable: [])
                }
            }
    }

    private var configuration: SubscriptionOfferViewStyleConfiguration {
        var shown: AnyView?
        if case .loading = answer {
            shown = placeholder ?? icon?(.loading)
        } else {
            shown = icon?(.unavailable)
        }
        var state = answer
        if case .product(let product) = source { state = .success([product], unavailable: []) }
        return SubscriptionOfferViewStyleConfiguration(
            activeOffer: state.products?.first.flatMap { chosenOffer($0, shop) },
            icon: SubscriptionOfferViewStyleConfiguration.Icon(content: shown), state: state,
            subscriptionStatus: [], visibleSubscription: state.products?.first, settings: shop)
    }
}
