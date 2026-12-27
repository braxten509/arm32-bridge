// A product sold through Apple's advanced commerce service.
//
// Used by games that sell large catalogs.
// Uses nothing below: without a store no such product can be fetched or bought.
//
// Main parts, in order: purchase options, the product, buying it, and its transactions.

import Foundation
import UIKit

extension AdvancedCommerceProduct {
    public struct PurchaseOption: Equatable, Hashable, Sendable {
        let key: String

        public static func onStorefrontChange(
            shouldContinuePurchase: @escaping @Sendable (Storefront) -> Bool
        ) -> AdvancedCommerceProduct.PurchaseOption {
            PurchaseOption(key: "onStorefrontChange")
        }
    }
}

extension AdvancedCommerceProduct.PurchaseOption: CustomDebugStringConvertible {
    public var debugDescription: String { key }
}

public struct AdvancedCommerceProduct: Identifiable {
    public typealias ProductType = Product.ProductType

    @usableFromInline
    internal let backing: BackingValue

    public let id: AdvancedCommerceProduct.ID
    public let type: AdvancedCommerceProduct.ProductType
    public let supportsMultiSeatPurchase: Bool

    public typealias ID = String

    public init(id: AdvancedCommerceProduct.ID) async throws {
        throw StoreKitError.notAvailableInStorefront
    }
}

extension AdvancedCommerceProduct {
    public typealias PurchaseResult = Product.PurchaseResult

    public func purchase(
        compactJWS: String, confirmIn viewController: UIViewController,
        options: Set<AdvancedCommerceProduct.PurchaseOption> = []
    ) async throws -> AdvancedCommerceProduct.PurchaseResult {
        .userCancelled
    }
}

extension AdvancedCommerceProduct {
    @inlinable public var latestTransaction: VerificationResult<Transaction>? {
        get async {
            await Transaction.latest(for: id)
        }
    }

    public var allTransactions: Transaction.Transactions { Transaction.all(for: id) }
    public var currentEntitlements: Transaction.Transactions { Transaction.currentEntitlements(for: id) }
}

extension AdvancedCommerceProduct: CustomDebugStringConvertible {
    @inlinable public var debugDescription: String {
        backing.debugDescription
    }
}

extension AdvancedCommerceProduct: Equatable {
    @inlinable public static func == (lhs: AdvancedCommerceProduct, rhs: AdvancedCommerceProduct) -> Bool {
        lhs.backing == rhs.backing
    }
}

extension AdvancedCommerceProduct: Hashable {
    @inlinable public func hash(into hasher: inout Hasher) {
        hasher.combine(backing)
    }
}

extension AdvancedCommerceProduct: Sendable {}
