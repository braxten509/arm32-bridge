// One group for every value that sorts the plans: an id, a period, a way of paying or billing.
//
// Used by programs that let the shop make their groups.
// Uses the plans the shop view hands down, so with no products there are no groups.
//
// Main parts, in order: drawing the groups, then the set by id, period, pricing model and billing.

import Foundation
import StoreKit
import SwiftUI

/// Sorts the plans by `value` and shows each group with its words and its label.
private struct PlanGroups<Value: Hashable>: View {
    let value: (Product) -> Value
    let label: (Value) -> AnyView
    let marketing: (Value) -> AnyView
    @Environment(\.shop) private var shop

    private struct Group: Identifiable {
        let id: Value
        var plans: [Product]
    }

    var body: some View {
        VStack(spacing: 12) {
            ForEach(groups) { group in
                VStack(spacing: 8) {
                    marketing(group.id)
                    label(group.id)
                    StyledPlanControls(
                        configuration: SubscriptionStoreControlStyleConfiguration(plans: group.plans, settings: shop))
                }
            }
        }
    }

    private var groups: [Group] {
        var groups: [Group] = []
        for plan in shop.plans {
            let key = value(plan)
            if let index = groups.firstIndex(where: { $0.id == key }) {
                groups[index].plans.append(plan)
            } else {
                groups.append(Group(id: key, plans: [plan]))
            }
        }
        return groups
    }
}

@MainActor @preconcurrency
public struct SubscriptionOptionGroupSet<GroupID, Label, MarketingContent>: StoreContent
where GroupID: Hashable, Label: View, MarketingContent: View {
    private let transform: (Product) -> GroupID
    private let label: (GroupID) -> Label
    private let marketing: (GroupID) -> MarketingContent

    nonisolated public init(
        idType: GroupID.Type = GroupID.self, groupedBy transform: @escaping (Product) -> GroupID,
        @ViewBuilder label: @escaping (GroupID) -> Label,
        @ViewBuilder marketingContent: @escaping (GroupID) -> MarketingContent
    ) {
        (self.transform, self.label, marketing) = (transform, label, marketingContent)
    }

    nonisolated public init(
        idType: GroupID.Type = GroupID.self, groupedBy transform: @escaping (Product) -> GroupID,
        @ViewBuilder label: @escaping (GroupID) -> Label
    ) where MarketingContent == AutomaticSubscriptionStoreMarketingContent {
        (self.transform, self.label) = (transform, label)
        marketing = { _ in AutomaticSubscriptionStoreMarketingContent() }
    }

    @MainActor @preconcurrency public var body: Never { return fatalError("A set has no body") }

    public typealias Body = Never

    @MainActor @preconcurrency public var _identifiedContent: IdentifiedStoreContent<some View> {
        let (label, marketing) = (self.label, self.marketing)
        return IdentifiedStoreContent(view: PlanGroups(
            value: transform, label: { AnyView(label($0)) }, marketing: { AnyView(marketing($0)) }))
    }
}

extension SubscriptionOptionGroupSet: Sendable {}

@MainActor @preconcurrency
public struct SubscriptionPeriodGroupSet<Label, MarketingContent>: StoreContent
where Label: View, MarketingContent: View {
    private let marketing: (Product.SubscriptionPeriod?) -> MarketingContent
    private let label: (Product.SubscriptionPeriod?) -> Label

    nonisolated public init(
        @ViewBuilder marketingContent: @escaping (Product.SubscriptionPeriod?) -> MarketingContent,
        @ViewBuilder label: @escaping (Product.SubscriptionPeriod?) -> Label
    ) {
        (marketing, self.label) = (marketingContent, label)
    }

    nonisolated public init(
        @ViewBuilder marketingContent: @escaping (Product.SubscriptionPeriod?) -> MarketingContent
    ) where Label == AutomaticSubscriptionOptionGroupLabel {
        marketing = marketingContent
        label = { _ in AutomaticSubscriptionOptionGroupLabel() }
    }

    nonisolated public init()
    where Label == AutomaticSubscriptionOptionGroupLabel,
          MarketingContent == AutomaticSubscriptionStoreMarketingContent {
        marketing = { _ in AutomaticSubscriptionStoreMarketingContent() }
        label = { _ in AutomaticSubscriptionOptionGroupLabel() }
    }

    @MainActor @preconcurrency public var body: some StoreContent {
        SubscriptionOptionGroupSet(
            groupedBy: { $0.subscription?.subscriptionPeriod }, label: label, marketingContent: marketing)
    }
}

extension SubscriptionPeriodGroupSet: Sendable {}

@MainActor @preconcurrency
public struct SubscriptionPricingModelGroupSet<Label, MarketingContent>: StoreContent
where Label: View, MarketingContent: View {
    private let marketing: (SubscriptionInfo.PricingTerms.PricingModel) -> MarketingContent
    private let label: (SubscriptionInfo.PricingTerms.PricingModel) -> Label

    nonisolated public init(
        @ViewBuilder marketingContent: @escaping (SubscriptionInfo.PricingTerms.PricingModel) -> MarketingContent,
        @ViewBuilder label: @escaping (SubscriptionInfo.PricingTerms.PricingModel) -> Label
    ) {
        (marketing, self.label) = (marketingContent, label)
    }

    nonisolated public init(
        @ViewBuilder marketingContent: @escaping (SubscriptionInfo.PricingTerms.PricingModel) -> MarketingContent
    ) where Label == AutomaticSubscriptionOptionGroupLabel {
        marketing = marketingContent
        label = { _ in AutomaticSubscriptionOptionGroupLabel() }
    }

    nonisolated public init()
    where Label == AutomaticSubscriptionOptionGroupLabel,
          MarketingContent == AutomaticSubscriptionStoreMarketingContent {
        marketing = { _ in AutomaticSubscriptionStoreMarketingContent() }
        label = { _ in AutomaticSubscriptionOptionGroupLabel() }
    }

    @MainActor @preconcurrency public var body: some StoreContent {
        let (label, marketing) = (self.label, self.marketing)
        return SubscriptionOptionGroupSet(
            groupedBy: { $0.subscription?.pricingTerms.first?.pricingModel },
            label: { model in
                if let model { label(model) }
            },
            marketingContent: { model in
                if let model { marketing(model) }
            })
    }
}

extension SubscriptionPricingModelGroupSet: Sendable {}

@MainActor @preconcurrency
public struct SubscriptionBillingPlanTypeGroupSet<Label, MarketingContent>: StoreContent
where Label: View, MarketingContent: View {
    private let marketing: (SubscriptionInfo.BillingPlanType) -> MarketingContent
    private let label: (SubscriptionInfo.BillingPlanType) -> Label

    nonisolated public init(
        @ViewBuilder marketingContent: @escaping (SubscriptionInfo.BillingPlanType) -> MarketingContent,
        @ViewBuilder label: @escaping (SubscriptionInfo.BillingPlanType) -> Label
    ) {
        (marketing, self.label) = (marketingContent, label)
    }

    nonisolated public init(
        @ViewBuilder marketingContent: @escaping (SubscriptionInfo.BillingPlanType) -> MarketingContent
    ) where Label == AutomaticSubscriptionOptionGroupLabel {
        marketing = marketingContent
        label = { _ in AutomaticSubscriptionOptionGroupLabel() }
    }

    nonisolated public init()
    where Label == AutomaticSubscriptionOptionGroupLabel,
          MarketingContent == AutomaticSubscriptionStoreMarketingContent {
        marketing = { _ in AutomaticSubscriptionStoreMarketingContent() }
        label = { _ in AutomaticSubscriptionOptionGroupLabel() }
    }

    @MainActor @preconcurrency public var body: some StoreContent {
        let (label, marketing) = (self.label, self.marketing)
        return SubscriptionOptionGroupSet(
            groupedBy: { $0.subscription?.pricingTerms.first?.billingPlanType },
            label: { plan in
                if let plan { label(plan) }
            },
            marketingContent: { plan in
                if let plan { marketing(plan) }
            })
    }
}

extension SubscriptionBillingPlanTypeGroupSet: Sendable {}
