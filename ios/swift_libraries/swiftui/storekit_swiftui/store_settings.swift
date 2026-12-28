// What programs say about the shop views above them, and the shop's actions in the settings.
//
// Used by the product, store and subscription views of this folder, and by programs that ask for a review.
// Uses StoreKit's own calls: nothing is for sale here, so a purchase ends as if it had been cancelled.
//
// Main parts, in order: the settings the views read, buying, the actions in the settings, the store
// buttons, what is told around a purchase, and offers.

import Foundation
import StoreKit
import SwiftUI
import UIKit

/// Everything the shop views read from those above them.
struct ShopSettings {
    var productStyles: [any ProductViewStyle] = []
    var buttonVisibility: [Int: Visibility] = [:]
    var purchaseStarted: ((Product) async -> Void)?
    var purchaseOptions: ((Product) async -> Set<Product.PurchaseOption>)?
    var purchaseCompleted: ((Product, Result<Product.PurchaseResult, any Error>) async -> Void)?
    var promotionalOffer: ((Product, Product.SubscriptionInfo) async -> Product.PurchaseOption?)?
    var preferredOffer: ((Product, Product.SubscriptionInfo, [Product.SubscriptionOffer])
        -> Product.SubscriptionOffer?)?
    var preferredTerms: ((Product, SubscriptionInfo) -> SubscriptionInfo.PricingTerms?)?
    var descriptionVisibility: Visibility = .automatic
    var hasIconBorder = false
    var controlStyle: (any SubscriptionStoreControlStyle)?
    var controlPlacement: SubscriptionStoreControlPlacementKey?
    var controlIcon: ((Product, Product.SubscriptionInfo) -> AnyView)?
    var controlBackground: AnyShapeStyle?
    var pickerItemBackground: (style: AnyShapeStyle, shape: AnyShape)?
    var buttonLabel: SubscriptionStoreButtonLabel = .automatic
    var signInAction: (() -> Void)?
    var policyDestinations: [SubscriptionStorePolicyKind: AnyView] = [:]
    var policyURLs: [SubscriptionStorePolicyKind: URL] = [:]
    var policyStyle: (primary: AnyShapeStyle, secondary: AnyShapeStyle?)?
    var offerStyle: Any?
    var offerButtonVisibility: Visibility = .automatic
    var offerDetailAction: (() -> Void)?
    var groupStyle = SubscriptionOptionGroupStyleOutput()
    /// The plans the subscription shop above asks the groups to sort.
    var plans: [Product] = []
}

private struct ShopSettingsKey: EnvironmentKey {
    static var defaultValue: ShopSettings { return ShopSettings() }
}

extension EnvironmentValues {
    var shop: ShopSettings {
        get { return self[ShopSettingsKey.self] }
        set { self[ShopSettingsKey.self] = newValue }
    }
}

extension View {
    /// Changes one thing of the shop's settings for the views below.
    nonisolated func shopSetting(_ change: @escaping (inout ShopSettings) -> Void) -> some View {
        return transformEnvironment(\.shop) { change(&$0) }
    }
}

/// Buys `product` with what the views above asked for, and tells them how it went.
@MainActor
func buy(
    _ product: Product, _ settings: ShopSettings, adding extra: Set<Product.PurchaseOption> = []
) async -> Result<Product.PurchaseResult, any Error> {
    await settings.purchaseStarted?(product)
    var options = extra
    if let asked = await settings.purchaseOptions?(product) { options.formUnion(asked) }
    if let ask = settings.promotionalOffer, let subscription = product.subscription,
        let offer = await ask(product, subscription) {
        options.insert(offer)
    }
    let result: Result<Product.PurchaseResult, any Error>
    do {
        result = .success(try await product.purchase(options: options))
    } catch {
        result = .failure(error)
    }
    await settings.purchaseCompleted?(product, result)
    return result
}

// MARK: Actions in the settings

@MainActor public struct RequestReviewAction {
    nonisolated init() {}

    @MainActor public func callAsFunction() {
        SKStoreReviewController.requestReview()
    }
}

extension RequestReviewAction: Sendable {}

@MainActor public struct DisplayMessageAction {
    nonisolated init() {}

    /// The store's messages can't be shown without the store.
    @MainActor public func callAsFunction(_ message: StoreKit.Message) throws {
        throw StoreKitError.notAvailableInStorefront
    }
}

extension DisplayMessageAction: Sendable {}

@MainActor @preconcurrency public struct PurchaseAction {
    let settings: ShopSettings

    @MainActor @preconcurrency public func callAsFunction(
        _ product: Product, options: Set<Product.PurchaseOption> = []
    ) async throws -> Product.PurchaseResult {
        return try await buy(product, settings, adding: options).get()
    }
}

extension PurchaseAction {
    @MainActor @preconcurrency public func callAsFunction(
        _ advancedCommerceProduct: AdvancedCommerceProduct, compactJWS: String,
        options: Set<AdvancedCommerceProduct.PurchaseOption> = []
    ) async throws -> AdvancedCommerceProduct.PurchaseResult {
        return .userCancelled
    }
}

extension PurchaseAction: Sendable {}

extension EnvironmentValues {
    public var requestReview: RequestReviewAction { return RequestReviewAction() }

    public var displayStoreKitMessage: DisplayMessageAction { return DisplayMessageAction() }

    @MainActor @preconcurrency public var purchase: PurchaseAction { return PurchaseAction(settings: shop) }
}

// MARK: Store buttons

public struct StoreButtonKind {
    let number: Int
    public static var restorePurchases: StoreButtonKind { return StoreButtonKind(number: 0) }
    public static var cancellation: StoreButtonKind { return StoreButtonKind(number: 1) }
    public static var redeemCode: StoreButtonKind { return StoreButtonKind(number: 2) }
    public static var signIn: StoreButtonKind { return StoreButtonKind(number: 3) }
    public static var policies: StoreButtonKind { return StoreButtonKind(number: 4) }
}

extension View {
    nonisolated public func storeButton(_ visibility: Visibility, for buttonKinds: StoreButtonKind...) -> some View {
        let numbers = buttonKinds.map(\.number)
        return shopSetting { settings in
            for number in numbers { settings.buttonVisibility[number] = visibility }
        }
    }

    // MARK: Around a purchase

    nonisolated public func onInAppPurchaseStart(perform action: ((Product) async -> ())?) -> some View {
        return shopSetting { $0.purchaseStarted = action }
    }

    nonisolated public func inAppPurchaseOptions(
        _ options: ((Product) async -> Set<Product.PurchaseOption>)?
    ) -> some View {
        return shopSetting { $0.purchaseOptions = options }
    }

    nonisolated public func onInAppPurchaseCompletion(
        perform action: ((Product, Result<Product.PurchaseResult, any Error>) async -> ())?
    ) -> some View {
        return shopSetting { $0.purchaseCompleted = action }
    }

    // MARK: Offers

    nonisolated public func preferredSubscriptionOffer(
        _ offer: @escaping (_ product: Product, _ subscription: Product.SubscriptionInfo,
                            _ eligibleOffers: [Product.SubscriptionOffer]) -> Product.SubscriptionOffer?
    ) -> some View {
        return shopSetting { $0.preferredOffer = offer }
    }

    nonisolated public func subscriptionPromotionalOffer(
        offer: @escaping (_ product: Product, _ subscriptionInfo: Product.SubscriptionInfo)
            -> Product.SubscriptionOffer?,
        signature: @escaping (_ product: Product, _ subscriptionInfo: Product.SubscriptionInfo,
                              _ promotionalOffer: Product.SubscriptionOffer) async throws
            -> Product.SubscriptionOffer.Signature
    ) -> some View {
        return shopSetting { settings in
            settings.promotionalOffer = { product, info in
                guard let chosen = offer(product, info), let id = chosen.id,
                    let signed = try? await signature(product, info, chosen) else { return nil }
                return .promotionalOffer(
                    offerID: id, keyID: signed.keyID, nonce: signed.nonce, signature: signed.signature,
                    timestamp: signed.timestamp)
            }
        }
    }

    nonisolated public func subscriptionPromotionalOffer(
        offer: @escaping (_ product: Product, _ subscriptionInfo: Product.SubscriptionInfo)
            -> Product.SubscriptionOffer?,
        compactJWS: @escaping (_ product: Product, _ subscriptionInfo: Product.SubscriptionInfo,
                               _ promotionalOffer: Product.SubscriptionOffer) async throws -> String
    ) -> some View {
        return shopSetting { settings in
            settings.promotionalOffer = { product, info in
                guard let chosen = offer(product, info), let id = chosen.id,
                    let signed = try? await compactJWS(product, info, chosen) else { return nil }
                return .custom(key: "promotionalOffer:" + id, value: signed)
            }
        }
    }

    nonisolated public func subscriptionIntroductoryOffer(
        applyOffer: @escaping (_ product: Product, _ subscriptionInfo: Product.SubscriptionInfo) -> Bool,
        compactJWS: @escaping (_ product: Product, _ subscriptionInfo: Product.SubscriptionInfo) async throws
            -> String
    ) -> some View {
        return shopSetting { settings in
            settings.promotionalOffer = { product, info in
                guard applyOffer(product, info), let signed = try? await compactJWS(product, info) else { return nil }
                return .custom(key: "introductoryOfferEligibility", value: signed)
            }
        }
    }

    nonisolated public func preferredSubscriptionPricingTerms(
        _ pricingTerms: @escaping (_ product: Product, _ subscriptionInfo: SubscriptionInfo)
            -> SubscriptionInfo.PricingTerms?
    ) -> some View {
        return shopSetting { $0.preferredTerms = pricingTerms }
    }

    nonisolated public func productIconBorder() -> some View {
        return shopSetting { $0.hasIconBorder = true }
    }

    @usableFromInline
    nonisolated internal func _productDescriptionHidden(_ hidden: Bool = true) -> some View {
        return shopSetting { $0.descriptionVisibility = hidden ? .hidden : .automatic }
    }

    @usableFromInline
    nonisolated internal func _productDescription(_ visibility: Visibility) -> some View {
        return shopSetting { $0.descriptionVisibility = visibility }
    }

    @_alwaysEmitIntoClient nonisolated public func productDescription(_ visibility: Visibility) -> some View {
        if #available(iOS 17.4, *) {
            return _productDescription(visibility)
        }
        return _productDescriptionHidden(visibility == .hidden)
    }
}
