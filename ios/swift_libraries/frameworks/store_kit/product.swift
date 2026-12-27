// A thing the store sells, and what it says about it.
//
// Used by games that list, show and buy what they sell.
// Uses nothing below: with no store on the phone there are never any products.
//
// Main parts, in order: the product type, the product, finding products, and price formatting.

import Foundation

public struct Product: Identifiable {
    public struct ProductType: RawRepresentable, Equatable, Hashable {
        public let rawValue: String

        public init(rawValue: String) { self.rawValue = rawValue }

        public static let consumable = ProductType(rawValue: "Consumable")
        public static let nonConsumable = ProductType(rawValue: "Non-Consumable")
        public static let nonRenewable = ProductType(rawValue: "Non-Renewing Subscription")
        public static let autoRenewable = ProductType(rawValue: "Auto-Renewable Subscription")
        public static let subscriptionBundle = ProductType(rawValue: "Subscription Bundle")
        public static let subscriptionSuite = ProductType(rawValue: "Subscription Suite")
    }

    @usableFromInline
    internal let backing: BackingValue

    public var jsonRepresentation: Data { backing.jsonData }

    public let id: String
    public let type: ProductType
    public let displayName: String
    public let description: String
    public let price: Decimal
    public let displayPrice: String
    public let isFamilyShareable: Bool
    public let supportsMultiSeatPurchase: Bool
    public let subscription: Product.SubscriptionInfo?

    @usableFromInline
    internal let priceLocaleStorage: Locale
}

extension Product: Equatable {
    @inlinable public static func == (lhs: Product, rhs: Product) -> Bool {
        lhs.backing == rhs.backing
    }
}

extension Product: Hashable {
    @inlinable public func hash(into hasher: inout Hasher) {
        hasher.combine(backing)
    }
}

extension Product: CustomDebugStringConvertible {
    @inlinable public var debugDescription: String {
        backing.debugDescription
    }
}

extension Product {
    /// The store knows none of the game's products: there is no store to ask.
    public static func products<Identifiers: Collection>(
        for identifiers: Identifiers
    ) async throws -> [Product] where Identifiers.Element == String {
        []
    }
}

extension Product {
    @inlinable public var latestTransaction: VerificationResult<Transaction>? {
        get async {
            await Transaction.latest(for: id)
        }
    }

    @inlinable public var currentEntitlement: VerificationResult<Transaction>? {
        get async {
            await Transaction.currentEntitlement(for: id)
        }
    }

    @inlinable public var currentEntitlements: Transaction.Transactions {
        Transaction.currentEntitlements(for: id)
    }
}

extension Product: Sendable {}
extension Product.ProductType: Sendable {}

extension Product {
    @usableFromInline
    internal var priceLocaleInternal: Locale { priceLocaleStorage }

    public var priceFormatStyle: Decimal.FormatStyle.Currency {
        let locale = priceLocaleInternal
        return Decimal.FormatStyle.Currency(code: locale.currency?.identifier ?? "", locale: locale)
    }

    public var subscriptionPeriodFormatStyle: Date.ComponentsFormatStyle {
        let locale = priceLocaleInternal
        var calendar = Calendar(identifier: .gregorian)
        calendar.locale = locale
        return Date.ComponentsFormatStyle(style: .spellOut, locale: locale, calendar: calendar)
    }

    public var subscriptionPeriodUnitFormatStyle: Product.SubscriptionPeriod.Unit.FormatStyle {
        Product.SubscriptionPeriod.Unit.FormatStyle(locale: priceLocaleInternal)
    }
}
