// What a subscription control style is given: the plans, sections and the things to press.
//
// Used by the built-in control styles and by styles programs write.
// Uses the shop's settings. The shop knows no product, so a style only gets plans a program handed over.
//
// Main parts, in order: the configuration, sections, one option, an option as a picker shows it, and
// what is only used by inlined code.

import Foundation
import StoreKit
import SwiftUI

public struct SubscriptionStoreControlStyleConfiguration {
    let plans: [Product]
    let settings: ShopSettings

    init(plans: [Product], settings: ShopSettings) { (self.plans, self.settings) = (plans, settings) }

    @MainActor @preconcurrency public struct Icon: View {
        @usableFromInline var icon: AnyView

        nonisolated init(_ icon: AnyView) { self.icon = icon }

        @MainActor @preconcurrency public var body: some View { icon }
    }

    public struct Section: Identifiable {
        public struct ID: Hashable {
            let number: Int
        }

        @MainActor @preconcurrency public struct Header: View {
            let content: AnyView

            @MainActor @preconcurrency public var body: some View { content }
        }

        @MainActor @preconcurrency public struct Footer: View {
            let content: AnyView

            @MainActor @preconcurrency public var body: some View { content }
        }

        public var id: SubscriptionStoreControlStyleConfiguration.Section.ID
        public var header: SubscriptionStoreControlStyleConfiguration.Section.Header?
        public var options: [SubscriptionStoreControlStyleConfiguration.Option]
        public var footer: SubscriptionStoreControlStyleConfiguration.Section.Footer?
    }

    @dynamicMemberLookup public struct Option {
        let product: Product
        let settings: ShopSettings

        public var subscription: Product { _read { yield product } }

        public var activeOffer: Product.SubscriptionOffer? {
            _read { yield chosenOffer(product, settings) }
        }

        public var preferredPricingTerms: SubscriptionInfo.PricingTerms? {
            return chosenTerms(product, settings)
        }

        public var icon: SubscriptionStoreControlStyleConfiguration.Icon? {
            return planIcon(product, settings)
        }

        public func subscribe() {
            subscribePlan(product, settings)
        }

        public subscript<T>(dynamicMember keyPath: KeyPath<Product, T>) -> T {
            return product[keyPath: keyPath]
        }

        public subscript<T>(dynamicMember keyPath: KeyPath<Product.SubscriptionInfo, T>) -> T? {
            return product.subscription?[keyPath: keyPath]
        }

        public subscript<T>(dynamicMember keyPath: KeyPath<Product.SubscriptionInfo, T?>) -> T? {
            return product.subscription.flatMap { $0[keyPath: keyPath] }
        }
    }

    @dynamicMemberLookup public struct PickerOption {
        let product: Product
        let settings: ShopSettings
        public let isSelected: Bool

        public var subscription: Product { _read { yield product } }

        public var icon: SubscriptionStoreControlStyleConfiguration.Icon? {
            return planIcon(product, settings)
        }

        public var activeOffer: Product.SubscriptionOffer? {
            _read { yield chosenOffer(product, settings) }
        }

        public var preferredPricingTerms: SubscriptionInfo.PricingTerms? {
            return chosenTerms(product, settings)
        }

        public subscript<T>(dynamicMember keyPath: KeyPath<Product, T>) -> T {
            return product[keyPath: keyPath]
        }

        public subscript<T>(dynamicMember keyPath: KeyPath<Product.SubscriptionInfo, T>) -> T? {
            return product.subscription?[keyPath: keyPath]
        }

        public subscript<T>(dynamicMember keyPath: KeyPath<Product.SubscriptionInfo, T?>) -> T? {
            return product.subscription.flatMap { $0[keyPath: keyPath] }
        }
    }

    public var descriptionVisibility: Visibility { return settings.descriptionVisibility }

    public var groupDisplayName: String { return plans.first?.subscription?.groupDisplayName ?? "" }

    /// The plan that renews next; without a store nothing renews.
    public var autoRenewPreference: Product? { return nil }

    public var sections: [SubscriptionStoreControlStyleConfiguration.Section] {
        return [Section(id: Section.ID(number: 0), header: nil, options: options, footer: nil)]
    }

    public var options: [SubscriptionStoreControlStyleConfiguration.Option] {
        return plans.map { Option(product: $0, settings: settings) }
    }

    public var allOptions: [Product] { return plans }
}

extension SubscriptionStoreControlStyleConfiguration.Icon: Sendable {}
extension SubscriptionStoreControlStyleConfiguration.Section.Header: Sendable {}
extension SubscriptionStoreControlStyleConfiguration.Section.Footer: Sendable {}

extension SubscriptionStoreControlStyleConfiguration.Option: Identifiable {
    public var id: Product.ID { return product.id }
}

extension SubscriptionStoreControlStyleConfiguration.Option: Equatable {
    public static func == (
        lhs: SubscriptionStoreControlStyleConfiguration.Option, rhs: SubscriptionStoreControlStyleConfiguration.Option
    ) -> Bool {
        return lhs.id == rhs.id
    }
}

extension SubscriptionStoreControlStyleConfiguration.Option: Hashable {
    public func hash(into hasher: inout Hasher) { hasher.combine(id) }
}

extension SubscriptionStoreControlStyleConfiguration.PickerOption: Identifiable {
    public var id: Product.ID { return product.id }
}

extension SubscriptionStoreControlStyleConfiguration.PickerOption: Equatable {
    public static func == (
        a: SubscriptionStoreControlStyleConfiguration.PickerOption,
        b: SubscriptionStoreControlStyleConfiguration.PickerOption
    ) -> Bool {
        return a.id == b.id && a.isSelected == b.isSelected
    }
}

extension SubscriptionStoreControlStyleConfiguration.PickerOption: Hashable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(id)
        hasher.combine(isSelected)
    }
}

/// The offer the views above prefer for a plan; no offer is open to a player without the store.
func chosenOffer(_ product: Product, _ settings: ShopSettings) -> Product.SubscriptionOffer? {
    guard let subscription = product.subscription else { return nil }
    return settings.preferredOffer?(product, subscription, [])
}

func chosenTerms(_ product: Product, _ settings: ShopSettings) -> SubscriptionInfo.PricingTerms? {
    guard let subscription = product.subscription else { return nil }
    return settings.preferredTerms?(product, subscription)
}

func planIcon(_ product: Product, _ settings: ShopSettings) -> SubscriptionStoreControlStyleConfiguration.Icon? {
    guard let make = settings.controlIcon, let subscription = product.subscription else { return nil }
    return SubscriptionStoreControlStyleConfiguration.Icon(make(product, subscription))
}

func subscribePlan(_ product: Product, _ settings: ShopSettings) {
    nonisolated(unsafe) let settings = settings
    Task { @MainActor in _ = await buy(product, settings) }
}

// MARK: Used by inlined code

extension SubscriptionStoreControlStyleConfiguration {
    @usableFromInline internal var visibleSubscriptionPlansInternal: [Product] { return plans }

    @usableFromInline internal var isEligibleForIntroOfferInternal: Bool { return false }

    @usableFromInline internal var currentPlanIDInternal: Product.ID? { return nil }

    @usableFromInline internal var hiddenCurrentPlanInternal: Product? { return nil }

    @usableFromInline internal func actionInternal(productID: Product.ID) {
        if let product = plans.first(where: { $0.id == productID }) { subscribePlan(product, settings) }
    }
}

extension SubscriptionStoreControlStyleConfiguration {
    @usableFromInline
    @MainActor @preconcurrency internal struct MarketingContent: View {
        @usableFromInline var content: AnyView

        nonisolated init(_ content: AnyView) { self.content = content }

        @usableFromInline
        @MainActor @preconcurrency internal var body: some View { content }
    }

    /// The program's own words stand above the controls, so a style has none left to show.
    @usableFromInline internal var marketingContentInternal: MarketingContent {
        return MarketingContent(AnyView(EmptyView()))
    }
}

extension SubscriptionStoreControlStyleConfiguration.MarketingContent: Sendable {}

@usableFromInline
internal struct SubscriptionItemBaseConfiguration<Icon> where Icon: View {}

@usableFromInline
internal enum SubscriptionItemBaseConfigurationCurrentOption: Hashable {
    case notSubscribed
    case isCurrent
    case currentIndex(Int)
    case hiddenCurrent(Product, Product.SubscriptionInfo)
}
