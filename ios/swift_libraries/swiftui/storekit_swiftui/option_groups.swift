// Groups of subscription plans, their labels and how they are arranged.
//
// Used by programs that sort their shop's plans.
// Uses the plans the shop view hands down; the shop knows none, so only given products are sorted.
//
// Main parts, in order: group styles, the automatic label, one group, a section, and what draws them.

import Foundation
import StoreKit
import SwiftUI

public struct SubscriptionOptionGroupStyleOutput {
    var kind = 0
}

public protocol SubscriptionOptionGroupStyle {
    func _transformStyle(_ style: inout SubscriptionOptionGroupStyleOutput)
}

public struct AutomaticSubscriptionOptionGroupStyle: SubscriptionOptionGroupStyle {
    public init() {}
    public func _transformStyle(_ style: inout SubscriptionOptionGroupStyleOutput) { style.kind = 0 }
}

public struct TabsSubscriptionOptionGroupStyle: SubscriptionOptionGroupStyle {
    public init() {}
    public func _transformStyle(_ style: inout SubscriptionOptionGroupStyleOutput) { style.kind = 1 }
}

public struct LinksSubscriptionOptionGroupStyle: SubscriptionOptionGroupStyle {
    public init() {}
    public func _transformStyle(_ style: inout SubscriptionOptionGroupStyleOutput) { style.kind = 2 }
}

extension SubscriptionOptionGroupStyle where Self == AutomaticSubscriptionOptionGroupStyle {
    public static var automatic: AutomaticSubscriptionOptionGroupStyle {
        return AutomaticSubscriptionOptionGroupStyle()
    }
}

extension SubscriptionOptionGroupStyle where Self == TabsSubscriptionOptionGroupStyle {
    public static var tabs: TabsSubscriptionOptionGroupStyle { return TabsSubscriptionOptionGroupStyle() }
}

extension SubscriptionOptionGroupStyle where Self == LinksSubscriptionOptionGroupStyle {
    public static var links: LinksSubscriptionOptionGroupStyle { return LinksSubscriptionOptionGroupStyle() }
}

@MainActor @preconcurrency public struct AutomaticSubscriptionOptionGroupLabel: View {
    let title: String

    nonisolated init(_ title: String = "Plans") { self.title = title }

    @MainActor @preconcurrency public var body: some View {
        Text(title).font(.headline)
    }
}

extension AutomaticSubscriptionOptionGroupLabel: Sendable {}

/// The plans of one group: its words, its label, and each plan that belongs to it.
private struct PlanGroup: View {
    let isIncluded: ((Product) -> Bool)?
    let header: AnyView?
    let marketing: AnyView?
    let footer: AnyView?
    @Environment(\.shop) private var shop

    var body: some View {
        let chosen = shop.plans.filter { isIncluded?($0) ?? false }
        VStack(spacing: 8) {
            if let marketing { marketing }
            if let header { header }
            if !chosen.isEmpty {
                StyledPlanControls(
                    configuration: SubscriptionStoreControlStyleConfiguration(plans: chosen, settings: shop))
            }
            if let footer { footer }
        }
    }
}

@MainActor @preconcurrency
public struct SubscriptionOptionGroup<Content, Label, MarketingContent>: StoreContent
where Content: StoreContent, Label: View, MarketingContent: View {
    private let isIncluded: ((Product) -> Bool)?
    private let content: Content?
    private let label: Label
    private let marketing: MarketingContent

    nonisolated private init(
        isIncluded: ((Product) -> Bool)?, content: Content?, label: Label, marketing: MarketingContent
    ) {
        (self.isIncluded, self.content, self.label, self.marketing) = (isIncluded, content, label, marketing)
    }

    nonisolated public init(
        isIncluded: @escaping (Product) -> Bool, @ViewBuilder label: () -> Label,
        @ViewBuilder marketingContent: () -> MarketingContent
    ) where Content == Never {
        self.init(isIncluded: isIncluded, content: nil, label: label(), marketing: marketingContent())
    }

    nonisolated public init(
        @StoreContentBuilder content: () -> Content, @ViewBuilder label: () -> Label,
        @ViewBuilder marketingContent: () -> MarketingContent
    ) {
        self.init(isIncluded: nil, content: content(), label: label(), marketing: marketingContent())
    }

    @MainActor @preconcurrency public var body: Never { return fatalError("A group has no body") }

    public typealias Body = Never

    @MainActor @preconcurrency public var _identifiedContent: IdentifiedStoreContent<some View> {
        return IdentifiedStoreContent(view: VStack(spacing: 8) {
            PlanGroup(isIncluded: isIncluded, header: AnyView(label), marketing: AnyView(marketing), footer: nil)
            if let content { content._identifiedContent.view }
        })
    }
}

extension SubscriptionOptionGroup: Sendable {}

extension SubscriptionOptionGroup where MarketingContent == AutomaticSubscriptionStoreMarketingContent {
    nonisolated public init(isIncluded: @escaping (Product) -> Bool, @ViewBuilder label: () -> Label)
    where Content == Never {
        self.init(
            isIncluded: isIncluded, content: nil, label: label(),
            marketing: AutomaticSubscriptionStoreMarketingContent())
    }

    nonisolated public init(@StoreContentBuilder content: () -> Content, @ViewBuilder label: () -> Label) {
        self.init(
            isIncluded: nil, content: content(), label: label(),
            marketing: AutomaticSubscriptionStoreMarketingContent())
    }
}

extension SubscriptionOptionGroup where Label == AutomaticSubscriptionOptionGroupLabel {
    nonisolated public init(
        isIncluded: @escaping (Product) -> Bool, @ViewBuilder marketingContent: () -> MarketingContent
    ) where Content == Never {
        self.init(
            isIncluded: isIncluded, content: nil, label: AutomaticSubscriptionOptionGroupLabel(),
            marketing: marketingContent())
    }

    nonisolated public init(
        @StoreContentBuilder content: () -> Content, @ViewBuilder marketingContent: () -> MarketingContent
    ) {
        self.init(
            isIncluded: nil, content: content(), label: AutomaticSubscriptionOptionGroupLabel(),
            marketing: marketingContent())
    }
}

extension SubscriptionOptionGroup
where Label == AutomaticSubscriptionOptionGroupLabel,
      MarketingContent == AutomaticSubscriptionStoreMarketingContent {
    nonisolated public init(isIncluded: @escaping (Product) -> Bool) where Content == Never {
        self.init(
            isIncluded: isIncluded, content: nil, label: AutomaticSubscriptionOptionGroupLabel(),
            marketing: AutomaticSubscriptionStoreMarketingContent())
    }

    nonisolated public init(@StoreContentBuilder content: () -> Content) {
        self.init(
            isIncluded: nil, content: content(), label: AutomaticSubscriptionOptionGroupLabel(),
            marketing: AutomaticSubscriptionStoreMarketingContent())
    }
}

extension SubscriptionOptionGroup where Label == Text {
    nonisolated public init(
        _ label: LocalizedStringKey, isIncluded: @escaping (Product) -> Bool,
        @ViewBuilder marketingContent: () -> MarketingContent
    ) where Content == Never {
        self.init(isIncluded: isIncluded, content: nil, label: Text(label), marketing: marketingContent())
    }

    @_disfavoredOverload nonisolated public init(
        _ label: some StringProtocol, isIncluded: @escaping (Product) -> Bool,
        @ViewBuilder marketingContent: () -> MarketingContent
    ) where Content == Never {
        self.init(isIncluded: isIncluded, content: nil, label: Text(label), marketing: marketingContent())
    }

    nonisolated public init(
        _ label: LocalizedStringKey, @StoreContentBuilder content: () -> Content,
        @ViewBuilder marketingContent: () -> MarketingContent
    ) {
        self.init(isIncluded: nil, content: content(), label: Text(label), marketing: marketingContent())
    }

    @_disfavoredOverload nonisolated public init(
        _ label: some StringProtocol, @StoreContentBuilder content: () -> Content,
        @ViewBuilder marketingContent: () -> MarketingContent
    ) {
        self.init(isIncluded: nil, content: content(), label: Text(label), marketing: marketingContent())
    }
}

extension SubscriptionOptionGroup
where Label == Text, MarketingContent == AutomaticSubscriptionStoreMarketingContent {
    nonisolated public init(_ label: LocalizedStringKey, isIncluded: @escaping (Product) -> Bool)
    where Content == Never {
        self.init(
            isIncluded: isIncluded, content: nil, label: Text(label),
            marketing: AutomaticSubscriptionStoreMarketingContent())
    }

    @_disfavoredOverload
    nonisolated public init(_ label: some StringProtocol, isIncluded: @escaping (Product) -> Bool)
    where Content == Never {
        self.init(
            isIncluded: isIncluded, content: nil, label: Text(label),
            marketing: AutomaticSubscriptionStoreMarketingContent())
    }

    nonisolated public init(_ label: LocalizedStringKey, @StoreContentBuilder content: () -> Content) {
        self.init(
            isIncluded: nil, content: content(), label: Text(label),
            marketing: AutomaticSubscriptionStoreMarketingContent())
    }

    @_disfavoredOverload
    nonisolated public init(_ label: some StringProtocol, @StoreContentBuilder content: () -> Content) {
        self.init(
            isIncluded: nil, content: content(), label: Text(label),
            marketing: AutomaticSubscriptionStoreMarketingContent())
    }
}

@MainActor @preconcurrency
public struct SubscriptionOptionSection<Header, Content, Footer>: StoreContent
where Header: View, Content: StoreContent, Footer: View {
    private let isIncluded: (Product) -> Bool
    private let header: Header
    private let footer: Footer

    nonisolated init(isIncluded: @escaping (Product) -> Bool, header: Header, footer: Footer) {
        (self.isIncluded, self.header, self.footer) = (isIncluded, header, footer)
    }

    @MainActor @preconcurrency public var body: Never { return fatalError("A section has no body") }

    public typealias Body = Never

    @MainActor @preconcurrency public var _identifiedContent: IdentifiedStoreContent<some View> {
        return IdentifiedStoreContent(view: PlanGroup(
            isIncluded: isIncluded, header: AnyView(header), marketing: nil, footer: AnyView(footer)))
    }
}

extension SubscriptionOptionSection: Sendable {}

extension SubscriptionOptionSection where Content == Never {
    nonisolated public init(
        isIncluded: @escaping (Product) -> Bool, @ViewBuilder header: () -> Header = EmptyView.init,
        @ViewBuilder footer: () -> Footer = EmptyView.init
    ) {
        self.init(isIncluded: isIncluded, header: header(), footer: footer())
    }
}

extension SubscriptionOptionSection where Header == Text, Content == Never {
    nonisolated public init(
        _ title: LocalizedStringKey, isIncluded: @escaping (Product) -> Bool,
        @ViewBuilder footer: () -> Footer = EmptyView.init
    ) {
        self.init(isIncluded: isIncluded, header: Text(title), footer: footer())
    }

    @_disfavoredOverload nonisolated public init(
        _ title: some StringProtocol, isIncluded: @escaping (Product) -> Bool,
        @ViewBuilder footer: () -> Footer = EmptyView.init
    ) {
        self.init(isIncluded: isIncluded, header: Text(title), footer: footer())
    }
}
