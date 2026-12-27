// Swift forms of pass properties, balances, identity descriptors and the pay later view.
//
// Used by apps that read transit or stored value passes and show Apple Pay offers.
// Uses the pass objects' Objective-C properties.
//
// Main parts, in order: blocked passes, balances, the pay later view, and identity cards.

import Foundation

extension PKStoredValuePassProperties {
    @_alwaysEmitIntoClient @objc public dynamic var isBlocked: Bool {
        @objc get {
            return isBlacklisted
        }
    }
}

extension PKTransitPassProperties {
    @_alwaysEmitIntoClient @objc public override dynamic var isBlocked: Bool {
        @objc get {
            return isBlacklisted
        }
    }
}

extension PKSuicaPassProperties {
    @_alwaysEmitIntoClient @objc public override dynamic var isBlocked: Bool {
        @objc get {
            return isBlacklisted
        }
    }
}

extension PKStoredValuePassBalance {
    public static func == (lhs: PKStoredValuePassBalance, rhs: PKStoredValuePassBalance) -> Bool {
        lhs.amount == rhs.amount && lhs.currencyCode == rhs.currencyCode && lhs.balanceType == rhs.balanceType
            && lhs.expiryDate == rhs.expiryDate
    }

    public var amount: Decimal {
        __amount.decimalValue
    }
}

extension PKPayLaterView {
    @MainActor @preconcurrency public convenience init(amount: Decimal, currency: Locale.Currency) {
        self.init(__amount: amount as NSDecimalNumber, currencyCode: currency.identifier)
    }

    @MainActor @preconcurrency public var amount: Decimal {
        get { __amount.decimalValue }
        set { __amount = newValue as NSDecimalNumber }
    }

    @MainActor @preconcurrency public var currency: Locale.Currency {
        get { Locale.Currency(value(forKey: "currencyCode") as? String ?? "USD") }
        set { setValue(newValue.identifier, forKey: "currencyCode") }
    }
}

@frozen public enum PKPayLater {
    public static func validate(amount: Decimal, currency: Locale.Currency) async -> Bool {
        // Pay later is offered for no amount on a phone that cannot pay.
        false
    }
}

extension PKPayLater: Sendable {}
extension PKPayLater: BitwiseCopyable {}

extension PKIdentityNationalIDCardDescriptor {
    public var region: Locale.Region? {
        get { (value(forKey: "regionCode") as? String).map { Locale.Region($0) } }
        set { setValue(newValue?.identifier, forKey: "regionCode") }
    }
}
