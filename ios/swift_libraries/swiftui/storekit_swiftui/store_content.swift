// What a subscription shop's groups are built from: `StoreContent` and its builder.
//
// Used by programs that write their shop's groups, and by `SubscriptionStoreView`.
// Uses SwiftUI's views: every piece of content is in the end one view.
//
// Main parts, in order: the protocol, content made of a view, the builder's pieces, the builder,
// and the settings that can be put on content.

import Foundation
import StoreKit
@_spi(Kits) import SwiftUI

@preconcurrency @MainActor public protocol StoreContent {
    associatedtype Body: StoreContent
    @StoreContentBuilder @MainActor @preconcurrency var body: Self.Body { get }
    associatedtype _IdentifiedView: View
    @MainActor @preconcurrency var _identifiedContent: IdentifiedStoreContent<Self._IdentifiedView> { get }
}

public struct IdentifiedStoreContent<IdentifiedView> where IdentifiedView: View {
    let view: IdentifiedView
}

extension StoreContent {
    @MainActor @preconcurrency public var _identifiedContent: IdentifiedStoreContent<some View> {
        return IdentifiedStoreContent(view: body._identifiedContent.view)
    }
}

extension Never: StoreContent {
    @MainActor @preconcurrency public var _identifiedContent: IdentifiedStoreContent<EmptyView> {
        fatalError("Never has no content")
    }
}

extension Optional: StoreContent where Wrapped: StoreContent {
    @MainActor @preconcurrency public var body: Never { return fatalError("Optional content has no body") }

    public typealias Body = Never

    @MainActor @preconcurrency public var _identifiedContent: IdentifiedStoreContent<some View> {
        return IdentifiedStoreContent(view: self.map { $0._identifiedContent.view })
    }
}

extension _ConditionalContent: StoreContent where TrueContent: StoreContent, FalseContent: StoreContent {
    public typealias Body = Never

    @MainActor @preconcurrency public var body: Never { return fatalError("Conditional content has no body") }

    @MainActor @preconcurrency public var _identifiedContent: IdentifiedStoreContent<some View> {
        return IdentifiedStoreContent(view: VStack(spacing: 8) {
            switch storage {
            case .trueContent(let content): content._identifiedContent.view
            case .falseContent(let content): content._identifiedContent.view
            }
        })
    }
}

@MainActor @preconcurrency
public struct TupleStoreContent<each Content>: StoreContent where repeat each Content: StoreContent {
    private let content: (repeat each Content)

    nonisolated init(_ content: repeat each Content) { self.content = (repeat each content) }

    @MainActor @preconcurrency public var body: Never { return fatalError("Tuple content has no body") }

    public typealias Body = Never

    @MainActor @preconcurrency
    public var _identifiedContent: IdentifiedStoreContent<TupleView<(repeat (each Content)._IdentifiedView)>> {
        return IdentifiedStoreContent(view: TupleView((repeat (each content)._identifiedContent.view)))
    }
}

extension TupleStoreContent: Sendable {}

/// Content whose type the program may not name, from `if #available`.
struct ErasedStoreContent: StoreContent {
    let view: AnyView

    nonisolated init(view: AnyView) { self.view = view }

    var body: Never { return fatalError("Erased content has no body") }

    var _identifiedContent: IdentifiedStoreContent<AnyView> { return IdentifiedStoreContent(view: view) }
}

@MainActor private func erased<Content: StoreContent>(_ content: Content) -> AnyView {
    return AnyView(content._identifiedContent.view)
}

@resultBuilder public struct StoreContentBuilder {
    public static func buildBlock<each Content>(
        _ content: repeat each Content
    ) -> TupleStoreContent<repeat each Content>
    where repeat each Content: StoreContent {
        return TupleStoreContent(repeat each content)
    }

    public static func buildExpression<Content>(_ content: Content) -> some StoreContent where Content: StoreContent {
        return content
    }

    public static func buildIf<Content>(_ section: Content?) -> Content? where Content: StoreContent {
        return section
    }

    public static func buildEither<TrueContent, FalseContent>(
        first: TrueContent
    ) -> _ConditionalContent<TrueContent, FalseContent> where TrueContent: StoreContent, FalseContent: StoreContent {
        return _ConditionalContent(storage: .trueContent(first))
    }

    public static func buildEither<TrueContent, FalseContent>(
        second: FalseContent
    ) -> _ConditionalContent<TrueContent, FalseContent> where TrueContent: StoreContent, FalseContent: StoreContent {
        return _ConditionalContent(storage: .falseContent(second))
    }

    public static func buildLimitedAvailability(_ content: any StoreContent) -> some StoreContent {
        return ErasedStoreContent(view: MainActor.assumeIsolated { erased(content) })
    }
}

/// Content with a setting of the shop changed for it.
struct SettingStoreContent<Base: StoreContent>: StoreContent {
    let base: Base
    let change: (inout ShopSettings) -> Void

    var body: Never { return fatalError("Changed content has no body") }

    var _identifiedContent: IdentifiedStoreContent<AnyView> {
        return IdentifiedStoreContent(view: AnyView(base._identifiedContent.view.shopSetting(change)))
    }
}

extension StoreContent {
    nonisolated func changingShop(_ change: @escaping (inout ShopSettings) -> Void) -> SettingStoreContent<Self> {
        return MainActor.assumeIsolated { SettingStoreContent(base: self, change: change) }
    }

    nonisolated public func storeButton(
        _ visibility: Visibility, for buttonKinds: StoreButtonKind...
    ) -> some StoreContent {
        let numbers = buttonKinds.map(\.number)
        return changingShop { settings in
            for number in numbers { settings.buttonVisibility[number] = visibility }
        }
    }

    nonisolated public func preferredSubscriptionPricingTerms(
        _ pricingTerms: @escaping (_ product: Product, _ subscriptionInfo: SubscriptionInfo)
            -> SubscriptionInfo.PricingTerms?
    ) -> some StoreContent {
        return changingShop { $0.preferredTerms = pricingTerms }
    }

    @MainActor @preconcurrency public func subscriptionStoreOptionGroupStyle(
        _ style: some SubscriptionOptionGroupStyle
    ) -> some StoreContent {
        return SettingStoreContent(base: self) { style._transformStyle(&$0.groupStyle) }
    }

    nonisolated public func subscriptionStoreControlStyle<S>(
        _ style: S, placement: S.Placement = .automatic
    ) -> some StoreContent where S: SubscriptionStoreControlStyle {
        let key = MainActor.assumeIsolated { placement.rawValue }
        return changingShop { settings in
            settings.controlStyle = style
            settings.controlPlacement = key
        }
    }

    nonisolated public func subscriptionStoreControlBackground(
        _ backgroundStyle: some ShapeStyle
    ) -> some StoreContent {
        let style = AnyShapeStyle(backgroundStyle)
        return changingShop { $0.controlBackground = style }
    }

    nonisolated public func subscriptionStoreControlBackground(
        _ backgroundStyle: SubscriptionStoreControlBackground
    ) -> some StoreContent {
        return changingShop { $0.controlBackground = controlStyle(of: backgroundStyle) }
    }

    nonisolated public func subscriptionStorePickerItemBackground(
        _ backgroundStyle: some ShapeStyle
    ) -> some StoreContent {
        let own = (style: AnyShapeStyle(backgroundStyle), shape: AnyShape(RoundedRectangle(cornerRadius: 12)))
        return changingShop { $0.pickerItemBackground = own }
    }

    nonisolated public func subscriptionStorePickerItemBackground(
        _ backgroundStyle: some ShapeStyle, in shape: some Shape
    ) -> some StoreContent {
        let own = (style: AnyShapeStyle(backgroundStyle), shape: AnyShape(shape))
        return changingShop { $0.pickerItemBackground = own }
    }

    @MainActor @preconcurrency public func productDescription(_ visibility: Visibility) -> some StoreContent {
        return SettingStoreContent(base: self) { $0.descriptionVisibility = visibility }
    }

    nonisolated public func subscriptionStoreButtonLabel(
        _ label: SubscriptionStoreButtonLabel
    ) -> some StoreContent {
        return changingShop { $0.buttonLabel = label }
    }
}
