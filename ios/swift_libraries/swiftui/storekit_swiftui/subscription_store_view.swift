// `SubscriptionStoreView`: the shop of a game's subscriptions.
//
// Used by programs that offer a subscription.
// Uses the shop's answer from `store_tasks.swift`, the control styles and the shop's buttons. The shop
// knows no product, so the program's own words are shown with a note that nothing can be had.
//
// Main parts, in order: which plans to show, the view, the built-in marketing words, and what it shows.

import Foundation
import StoreKit
import SwiftUI

extension Product {
    public struct SubscriptionRelationship: OptionSet, Hashable {
        public var rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }
        public static let current = SubscriptionRelationship(rawValue: 1)
        public static let downgrade = SubscriptionRelationship(rawValue: 2)
        public static let crossgrade = SubscriptionRelationship(rawValue: 4)
        public static let upgrade = SubscriptionRelationship(rawValue: 8)
        public static let all: SubscriptionRelationship = [.current, .downgrade, .crossgrade, .upgrade]
    }
}

/// Where a subscription shop gets its products from.
enum PlanSource {
    case group(String)
    case ids([Product.ID])
    case products([Product])
}

@MainActor @preconcurrency
public struct SubscriptionStoreView<Content>: View where Content: View {
    private let source: PlanSource
    private let content: Content

    nonisolated init(source: PlanSource, content: Content) {
        (self.source, self.content) = (source, content)
    }

    nonisolated public init(
        groupID: String, visibleRelationships: Product.SubscriptionRelationship = .all,
        @ViewBuilder marketingContent: () -> Content
    ) {
        self.init(source: .group(groupID), content: marketingContent())
    }

    nonisolated public init(productIDs: some Collection<Product.ID>, @ViewBuilder marketingContent: () -> Content) {
        self.init(source: .ids(Array(productIDs)), content: marketingContent())
    }

    nonisolated public init(subscriptions: some Collection<Product>, @ViewBuilder marketingContent: () -> Content) {
        self.init(source: .products(Array(subscriptions)), content: marketingContent())
    }

    nonisolated public init(groupID: String, visibleRelationships: Product.SubscriptionRelationship = .all)
    where Content == AutomaticSubscriptionStoreMarketingContent {
        self.init(source: .group(groupID), content: AutomaticSubscriptionStoreMarketingContent())
    }

    nonisolated public init(productIDs: some Collection<Product.ID>)
    where Content == AutomaticSubscriptionStoreMarketingContent {
        self.init(source: .ids(Array(productIDs)), content: AutomaticSubscriptionStoreMarketingContent())
    }

    nonisolated public init(subscriptions: some Collection<Product>)
    where Content == AutomaticSubscriptionStoreMarketingContent {
        self.init(source: .products(Array(subscriptions)), content: AutomaticSubscriptionStoreMarketingContent())
    }

    @MainActor @preconcurrency public var body: some View {
        PlanShop(source: source, content: content)
    }
}

extension SubscriptionStoreView {
    nonisolated public init<C>(
        groupID: String, visibleRelationships: Product.SubscriptionRelationship = .all,
        @StoreContentBuilder content: () -> C
    ) where Content == SubscriptionStoreContentView<C>, C: StoreContent {
        self.init(source: .group(groupID), content: SubscriptionStoreContentView(content()))
    }

    nonisolated public init<C>(subscriptions: some Collection<Product>, @StoreContentBuilder content: () -> C)
    where Content == SubscriptionStoreContentView<C>, C: StoreContent {
        self.init(source: .products(Array(subscriptions)), content: SubscriptionStoreContentView(content()))
    }

    nonisolated public init<C>(productIDs: some Collection<Product.ID>, @StoreContentBuilder content: () -> C)
    where Content == SubscriptionStoreContentView<C>, C: StoreContent {
        self.init(source: .ids(Array(productIDs)), content: SubscriptionStoreContentView(content()))
    }
}

extension SubscriptionStoreView: Sendable {}

@MainActor @preconcurrency
public struct SubscriptionStoreContentView<Content>: View where Content: StoreContent {
    private let content: Content

    nonisolated init(_ content: Content) { self.content = content }

    @MainActor @preconcurrency public var body: some View {
        content._identifiedContent.view
    }
}

extension SubscriptionStoreContentView: Sendable {}

@MainActor @preconcurrency public struct AutomaticSubscriptionStoreMarketingContent: View {
    nonisolated init() {}

    @MainActor @preconcurrency public var body: some View {
        VStack(spacing: 8) {
            Image(systemName: "star.circle.fill").font(.system(size: 56)).foregroundStyle(Color.accentColor)
            Text("Subscribe").font(.title.weight(.bold))
        }
        .padding(.vertical, 24)
    }
}

extension AutomaticSubscriptionStoreMarketingContent: Sendable {}

/// Asks the shop for the plans and shows them with the style set.
private struct PlanShop<Content: View>: View {
    let source: PlanSource
    let content: Content
    @State private var answer: Product.CollectionTaskState = .loading
    @Environment(\.shop) private var shop

    var body: some View {
        ScrollView {
            VStack(spacing: 16) {
                content.shopSetting { $0.plans = plans }
                controls
                ShopButtons()
            }
            .frame(maxWidth: .infinity)
            .padding(16)
        }
        .task { @MainActor in
            switch source {
            case .group: answer = .success([], unavailable: [])
            case .ids(let ids): answer = await askShop(forAll: ids)
            case .products(let products): answer = .success(products, unavailable: [])
            }
        }
    }

    private var plans: [Product] {
        if case .products(let products) = source { return products }
        return answer.products ?? []
    }

    @ViewBuilder private var controls: some View {
        if !plans.isEmpty {
            StyledPlanControls(
                configuration: SubscriptionStoreControlStyleConfiguration(plans: plans, settings: shop))
        } else if case .loading = answer {
            ProgressView()
        } else {
            VStack(spacing: 6) {
                Image(systemName: "exclamationmark.triangle").font(.title)
                Text("Subscriptions Unavailable").font(.headline)
                Text("No subscriptions can be bought here.").font(.subheadline).foregroundStyle(.secondary)
            }
            .padding(.vertical, 12)
        }
    }
}
