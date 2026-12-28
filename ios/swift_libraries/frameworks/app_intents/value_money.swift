// An amount of money and a way of paying, as values of an intent.
//
// Used by intents about buying and sending money.
// Uses the value protocol and the display representations. Nothing here touches real accounts or payments.
//
// Main parts, in order: the amount, then the way of paying.

import Foundation

public struct IntentCurrencyAmount: Equatable, Hashable, @unchecked Sendable {
    public let amount: Decimal
    public let currencyCode: String

    public init(amount: Decimal, currencyCode: String) {
        self.amount = amount
        self.currencyCode = currencyCode
    }
}

extension IntentCurrencyAmount: DisplayRepresentable {
    public static var typeDisplayRepresentation: TypeDisplayRepresentation { "Amount" }

    public var displayRepresentation: DisplayRepresentation {
        let shown = amount.formatted(.currency(code: currencyCode))
        return DisplayRepresentation(title: LocalizedStringResource(stringLiteral: shown))
    }
}

extension IntentCurrencyAmount: _IntentValue {
    public typealias ValueType = IntentCurrencyAmount
    public typealias UnwrappedType = IntentCurrencyAmount

    public static var defaultResolverSpecification: EmptyResolverSpecification<IntentCurrencyAmount> {
        EmptyResolverSpecification()
    }
}

public struct IntentPaymentMethod: Sendable {
    private let kind: PaymentType
    private let shownName: String?
    private let hint: String?
    private let picture: DisplayRepresentation.Image?

    public init(
        type: IntentPaymentMethod.PaymentType, name: LocalizedStringResource? = nil,
        identificationHint: String? = nil, icon: DisplayRepresentation.Image? = nil
    ) {
        kind = type
        shownName = name.map { String(localized: $0) }
        hint = identificationHint
        picture = icon
    }

    public var paymentType: IntentPaymentMethod.PaymentType { kind }

    public var name: String? { shownName }

    public var icon: DisplayRepresentation.Image? { picture }

    public var identificationHint: String? { hint }
}

extension IntentPaymentMethod {
    public enum PaymentType: Sendable {
        case unknown, checking, savings, brokerage, debit, credit, prepaid, store, applePay
    }
}

extension IntentPaymentMethod: DisplayRepresentable {
    public static var typeDisplayRepresentation: TypeDisplayRepresentation { "Payment Method" }

    public var displayRepresentation: DisplayRepresentation {
        let title = shownName ?? "\(kind)"
        return DisplayRepresentation(title: LocalizedStringResource(stringLiteral: title), image: picture)
    }
}

extension IntentPaymentMethod: _IntentValue {
    public typealias ValueType = IntentPaymentMethod
    public typealias UnwrappedType = IntentPaymentMethod

    public static var defaultResolverSpecification: EmptyResolverSpecification<IntentPaymentMethod> {
        EmptyResolverSpecification()
    }
}
