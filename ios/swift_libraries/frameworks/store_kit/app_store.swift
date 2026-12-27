// Answers App Store queries on a device without a storefront.
//
// Used by games checking payments, reviews, and subscriptions.
// Uses the original StoreKit payment and review calls.
//
// Main parts, in order: app store calls and sheets, signing environments, and platforms.

import Foundation
import UIKit

public enum AppStore {
    public static var canMakePayments: Bool { SKPaymentQueue.canMakePayments() }
    public static var deviceVerificationID: UUID? { nil }
    public static var ageRatingCode: Int? { get async { nil } }

    public static func sync() async throws {
        throw StoreKitError.notAvailableInStorefront
    }

    @MainActor public static func requestReview(in scene: UIWindowScene) {
        SKStoreReviewController.requestReview(in: scene)
    }

    @MainActor public static func showManageSubscriptions(in scene: UIWindowScene) async throws {
        throw StoreKitError.notAvailableInStorefront
    }

    @MainActor public static func showManageSubscriptions(
        in scene: UIWindowScene, subscriptionGroupID: String
    ) async throws {
        throw StoreKitError.notAvailableInStorefront
    }

    /// The sheet where a code is typed in needs the store.
    @MainActor public static func presentOfferCodeRedeemSheet(in scene: UIWindowScene) async throws {
        throw StoreKitError.notAvailableInStorefront
    }

    @MainActor public static func presentOfferCodeRedeemSheet(
        from viewController: UIViewController, options: Set<RedeemOption> = []
    ) async throws -> VerificationResult<Transaction> {
        throw StoreKitError.userCancelled
    }

    @MainActor public static func presentMerchandising(
        _ kind: AppStoreMerchandisingKind, from controller: UIViewController
    ) async throws -> AppStoreMerchandisingKind.PresentationResult {
        throw StoreKitError.notAvailableInStorefront
    }

    @MainActor public static func presentMultiSeatInvitationSheet(
        from controller: UIViewController, originalTransactionID: UInt64
    ) async throws {
        throw StoreKitError.notAvailableInStorefront
    }

    @MainActor public static func presentMultiSeatDataSharingConsentSheet(
        from controller: UIViewController, originalTransactionID: UInt64
    ) async throws {
        throw StoreKitError.notAvailableInStorefront
    }

    @usableFromInline internal static var canMakePaymentsAsyncUsableFromInline: Bool {
        get async throws { canMakePayments }
    }
}

extension AppStore: Sendable {}

extension AppStore {
    public struct Environment: RawRepresentable, Equatable, Hashable, Sendable {
        public let rawValue: String

        public init(rawValue: String) { self.rawValue = rawValue }

        public static let production = Self(rawValue: "Production")
        public static let sandbox = Self(rawValue: "Sandbox")
        public static let xcode = Self(rawValue: "Xcode")
    }

    public struct Platform: RawRepresentable, Equatable, Hashable, Sendable {
        public let rawValue: String

        public init(rawValue: String) { self.rawValue = rawValue }

        public static let iOS = Self(rawValue: "IOS")
        public static let macOS = Self(rawValue: "MAC_OS")
        public static let tvOS = Self(rawValue: "TV_OS")
        public static let visionOS = Self(rawValue: "VISION_OS")

        @available(iOS 18.4, *)
        @backDeployed(before: iOS 27.0)
        public static var managed: Self { Self(rawValue: "MANAGED") }
    }
}
