// Turns a loose JSON value into the Swift type a field has.
//
// Used by the store's data and by the code Swift copies into games.
// Uses the value itself; each type answers nil for a value that is not of its kind.
//
// Main parts, in order: numbers, Foundation's types, collections, and the store's own types.

import Foundation

extension Date {
    @_alwaysEmitIntoClient internal init(unixEpochMS: Int64) {
        let timeSince1970InSeconds = Double(unixEpochMS) / 1000.0
        self = Date(timeIntervalSince1970: timeSince1970InSeconds)
    }
}

extension BinaryInteger {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        var found: Self?
        switch value {
        case .number(let number): found = Self(exactly: number)
        case .bigInt(let number): found = Self(exactly: number)
        case .string(let text): found = Int64(text).flatMap { Self(exactly: $0) }
        default: found = nil
        }
        guard let found else { return nil }
        self = found
    }
}

extension BinaryFloatingPoint {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        switch value {
        case .number(let number): self.init(number)
        case .bigInt(let number): self.init(number)
        case .string(let text):
            guard let number = Double(text) else { return nil }
            self.init(number)
        default: return nil
        }
    }
}

extension Date {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        guard let milliseconds = Int64(value) else { return nil }
        self.init(unixEpochMS: milliseconds)
    }
}

extension Data {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        guard case .string(let text) = value, let data = Data(base64Encoded: text) else { return nil }
        self = data
    }
}

extension String {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        guard case .string(let text) = value else { return nil }
        self = text
    }
}

extension Decimal {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        switch value {
        case .number(let number): self.init(number)
        case .bigInt(let number): self.init(number)
        case .string(let text):
            guard let number = Decimal(string: text) else { return nil }
            self = number
        default: return nil
        }
    }
}

extension Bool {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        switch value {
        case .bool(let flag): self = flag
        case .number(let number) where number == 0 || number == 1: self = number == 1
        default: return nil
        }
    }
}

extension UUID {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        guard case .string(let text) = value, let identifier = UUID(uuidString: text) else { return nil }
        self = identifier
    }
}

extension Array where Element == BackingValue {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        guard case .array(let items) = value else { return nil }
        self = items
    }
}

extension Dictionary where Key == String, Value == BackingValue {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        guard case .dictionary(let entries) = value else { return nil }
        self = entries
    }
}

extension AppStore.Environment {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        guard case .string(let text) = value else { return nil }
        self.init(rawValue: text)
    }
}

extension Transaction.Reason {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        guard case .string(let text) = value else { return nil }
        self.init(rawValue: text)
    }
}

extension Transaction.Offer.PaymentMode {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        guard case .string(let text) = value else { return nil }
        self.init(rawValue: text)
    }
}

extension Locale.Currency {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        guard case .string(let text) = value else { return nil }
        self.init(text)
    }
}

extension Product.SubscriptionPeriod {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        guard case .string(let text) = value, let period = try? Product.SubscriptionPeriod(from8601String: text) else {
            return nil
        }
        self = period
    }
}

extension BackingValue {
    @usableFromInline
    internal init?(_ value: BackingValue) {
        self = value
    }
}
