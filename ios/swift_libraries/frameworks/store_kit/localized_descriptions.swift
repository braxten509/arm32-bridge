// The names a player reads for the store's kinds and states.
//
// Used by games that show them.
// Uses nothing else.
//
// Main parts, in order: product and subscription kinds, offers, periods, transactions, and messages.

import Foundation

extension Product.ProductType {
    public var localizedDescription: String {
        switch self {
        case .consumable: return "Consumable"
        case .nonConsumable: return "Non-Consumable"
        case .nonRenewable: return "Non-Renewing Subscription"
        case .autoRenewable: return "Auto-Renewable Subscription"
        case .subscriptionBundle: return "Subscription Bundle"
        case .subscriptionSuite: return "Subscription Suite"
        default: return rawValue
        }
    }
}

extension Product.SubscriptionInfo.RenewalState {
    public var localizedDescription: String {
        switch self {
        case .subscribed: return "Subscribed"
        case .expired: return "Expired"
        case .inBillingRetryPeriod: return "In Billing Retry Period"
        case .inGracePeriod: return "In Grace Period"
        case .revoked: return "Revoked"
        default: return "Unknown"
        }
    }
}

extension Product.SubscriptionInfo.RenewalInfo.ExpirationReason {
    public var localizedDescription: String {
        switch self {
        case .autoRenewDisabled: return "Auto-Renew Disabled"
        case .billingError: return "Billing Error"
        case .didNotConsentToPriceIncrease: return "Did Not Consent to Price Increase"
        case .productUnavailable: return "Product Unavailable"
        case .unbundled: return "Unbundled"
        default: return "Unknown"
        }
    }
}

extension Product.SubscriptionInfo.RenewalInfo.PriceIncreaseStatus {
    public var localizedDescription: String {
        switch self {
        case .noIncreasePending: return "No Increase Pending"
        case .pending: return "Pending"
        case .agreed: return "Agreed"
        }
    }
}

extension Product.SubscriptionOffer.OfferType {
    public var localizedDescription: String {
        switch self {
        case .introductory: return "Introductory Offer"
        case .promotional: return "Promotional Offer"
        case .winBack: return "Win-Back Offer"
        default: return rawValue
        }
    }
}

extension Transaction.OfferType {
    public var localizedDescription: String {
        switch self {
        case .introductory: return "Introductory Offer"
        case .promotional: return "Promotional Offer"
        case .code: return "Offer Code"
        case .winBack: return "Win-Back Offer"
        case .retention: return "Retention Offer"
        default: return "Unknown"
        }
    }
}

extension Product.SubscriptionOffer.PaymentMode {
    public var localizedDescription: String {
        switch self {
        case .payAsYouGo: return "Pay As You Go"
        case .payUpFront: return "Pay Up Front"
        case .freeTrial: return "Free Trial"
        default: return rawValue
        }
    }
}

extension Product.SubscriptionPeriod.Unit {
    public var localizedDescription: String {
        switch self {
        case .day: return "Day"
        case .week: return "Week"
        case .month: return "Month"
        case .year: return "Year"
        }
    }
}

extension Transaction.RevocationReason {
    public var localizedDescription: String {
        switch self {
        case .developerIssue: return "Developer Issue"
        case .upgradedToBundle: return "Upgraded to Bundle"
        default: return "Other"
        }
    }
}

extension Transaction.OwnershipType {
    public var localizedDescription: String {
        switch self {
        case .purchased: return "Purchased"
        case .familyShared: return "Family Shared"
        case .assigned: return "Assigned"
        default: return rawValue
        }
    }
}

extension Message.Reason {
    public var localizedDescription: String {
        switch self {
        case .generic: return "Generic"
        case .priceIncreaseConsent: return "Price Increase Consent"
        case .billingIssue: return "Billing Issue"
        case .winBackOffer: return "Win-Back Offer"
        default: return "Unknown"
        }
    }
}
