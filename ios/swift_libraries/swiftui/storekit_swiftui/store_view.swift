// `StoreView`: a list of the things the shop sells, with its buttons below.
//
// Used by programs that show their whole shop at once.
// Uses the shop's answer from `store_tasks.swift`, `ProductView`, and the buttons shared with the
// subscription shop.
//
// Main parts, in order: the view, its initializers, what it shows, and the shop's buttons.

import Foundation
import StoreKit
import SwiftUI

@MainActor @preconcurrency
public struct StoreView<Icon, PlaceholderIcon>: View where Icon: View, PlaceholderIcon: View {
    private let ids: [Product.ID]
    private let products: [Product]?
    private let icon: ((Product, ProductIconPhase) -> AnyView)?
    private let placeholder: AnyView?

    private nonisolated init(
        ids: [Product.ID], products: [Product]?, icon: ((Product, ProductIconPhase) -> AnyView)?,
        placeholder: AnyView?
    ) {
        (self.ids, self.products, self.icon, self.placeholder) = (ids, products, icon, placeholder)
    }

    nonisolated public init(
        ids productIDs: some Collection<Product.ID>,
        @ViewBuilder icon: @escaping (Product, ProductIconPhase) -> Icon,
        @ViewBuilder placeholderIcon: () -> PlaceholderIcon
    ) {
        self.init(
            ids: Array(productIDs), products: nil, icon: { AnyView(icon($0, $1)) },
            placeholder: AnyView(placeholderIcon()))
    }

    nonisolated public init(
        ids productIDs: some Collection<Product.ID>, prefersPromotionalIcon: Bool = false,
        @ViewBuilder icon: @escaping (Product) -> Icon, @ViewBuilder placeholderIcon: () -> PlaceholderIcon
    ) {
        self.init(
            ids: Array(productIDs), products: nil, icon: { product, _ in AnyView(icon(product)) },
            placeholder: AnyView(placeholderIcon()))
    }

    nonisolated public init(
        ids productIDs: some Collection<Product.ID>, prefersPromotionalIcon: Bool = false,
        @ViewBuilder icon: @escaping (Product) -> Icon
    ) where PlaceholderIcon == AutomaticProductPlaceholderIcon {
        self.init(
            ids: Array(productIDs), products: nil, icon: { product, _ in AnyView(icon(product)) },
            placeholder: AnyView(AutomaticProductPlaceholderIcon()))
    }

    nonisolated public init(
        products: some Collection<Product>, @ViewBuilder icon: @escaping (Product, ProductIconPhase) -> Icon
    ) where PlaceholderIcon == EmptyView {
        let all = Array(products)
        self.init(ids: all.map(\.id), products: all, icon: { AnyView(icon($0, $1)) }, placeholder: nil)
    }

    nonisolated public init(
        products: some Collection<Product>, prefersPromotionalIcon: Bool = false,
        @ViewBuilder icon: @escaping (Product) -> Icon
    ) where PlaceholderIcon == EmptyView {
        let all = Array(products)
        self.init(
            ids: all.map(\.id), products: all, icon: { product, _ in AnyView(icon(product)) }, placeholder: nil)
    }

    nonisolated public init(ids productIDs: some Collection<Product.ID>, prefersPromotionalIcon: Bool = false)
    where Icon == EmptyView, PlaceholderIcon == EmptyView {
        self.init(ids: Array(productIDs), products: nil, icon: nil, placeholder: nil)
    }

    nonisolated public init(products: some Collection<Product>, prefersPromotionalIcon: Bool = false)
    where Icon == EmptyView, PlaceholderIcon == EmptyView {
        let all = Array(products)
        self.init(ids: all.map(\.id), products: all, icon: nil, placeholder: nil)
    }

    @MainActor @preconcurrency public var body: some View {
        ProductList(ids: ids, known: products, icon: icon, placeholder: placeholder)
    }
}

extension StoreView: Sendable {}

private struct ProductList: View {
    let ids: [Product.ID]
    let known: [Product]?
    let icon: ((Product, ProductIconPhase) -> AnyView)?
    let placeholder: AnyView?
    @State private var answer: Product.CollectionTaskState = .loading

    var body: some View {
        content
            .task(id: ids) { @MainActor in
                if known == nil { answer = await askShop(forAll: ids) }
            }
    }

    @ViewBuilder private var content: some View {
        let products = known ?? answer.products
        if let products, !products.isEmpty {
            ScrollView {
                VStack(spacing: 8) {
                    ForEach(products) { product in
                        row(product)
                    }
                    ShopButtons()
                }
                .padding(16)
            }
        } else if case .loading = answer, known == nil {
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            VStack(spacing: 8) {
                ContentUnavailableView(
                    "Store Unavailable", systemImage: "exclamationmark.triangle",
                    description: Text("No in-app purchases are available."))
                ShopButtons()
            }
        }
    }

    private func row(_ product: Product) -> some View {
        let icon = self.icon
        return Group {
            if let icon {
                ProductView<AnyView, EmptyView>(product) { phase in icon(product, phase) }
            } else {
                ProductView<EmptyView, EmptyView>(product, prefersPromotionalIcon: false)
            }
        }
    }
}

/// The buttons a shop shows below what it sells, as far as the views above want them.
struct ShopButtons: View {
    @Environment(\.shop) private var shop
    @Environment(\.dismiss) private var dismiss
    @Environment(\.isPresented) private var isPresented

    var body: some View {
        VStack(spacing: 10) {
            if shows(.signIn), let signIn = shop.signInAction {
                Button("Sign In") { signIn() }
            }
            if shows(.restorePurchases) {
                Button("Restore Purchases") { Task { try? await AppStore.sync() } }
            }
            if shows(.redeemCode) {
                Button("Redeem Code") {}.disabled(true)
            }
            if shows(.policies) { PolicyLinks() }
            if isPresented && shop.buttonVisibility[StoreButtonKind.cancellation.number] != .hidden {
                Button("Close") { dismiss() }
            }
        }
        .font(.footnote)
    }

    private func shows(_ kind: StoreButtonKind) -> Bool {
        return shop.buttonVisibility[kind.number] == .visible
    }
}

/// The links to the terms and the privacy rules the program named.
private struct PolicyLinks: View {
    @Environment(\.shop) private var shop
    @Environment(\.openURL) private var openURL
    @State private var shown: SubscriptionStorePolicyKind?

    var body: some View {
        HStack(spacing: 6) {
            link("Terms of Service", .termsOfService)
            Text("and").foregroundStyle(.secondary)
            link("Privacy Policy", .privacyPolicy)
        }
        .sheet(isPresented: Binding(get: { shown != nil }, set: { if !$0 { shown = nil } })) {
            if let shown, let destination = shop.policyDestinations[shown] { destination }
        }
    }

    private func link(_ title: String, _ kind: SubscriptionStorePolicyKind) -> some View {
        Button(title) {
            if let url = shop.policyURLs[kind] {
                openURL(url)
            } else if shop.policyDestinations[kind] != nil {
                shown = kind
            }
        }
        .foregroundStyle(shop.policyStyle?.primary ?? AnyShapeStyle(Color.accentColor))
        .disabled(shop.policyURLs[kind] == nil && shop.policyDestinations[kind] == nil)
    }
}
