// How long a subscription lasts, and how that reads.
//
// Used by games that show a subscription's length and price.
// Uses Foundation's calendar and format styles.
//
// Main parts, in order: the period and its units, dates and formatting, and the usual periods.

import Foundation

public typealias SubscriptionPeriod = Product.SubscriptionPeriod

extension Product {
    public struct SubscriptionPeriod: Equatable, Hashable {
        public enum Unit: Equatable, Hashable {
            case day
            case week
            case month
            case year
        }

        public let unit: Unit
        public let value: Int

        /// Reads the ISO 8601 form, such as "P1W" or "P3M".
        @usableFromInline
        internal init(from8601String string: String) throws {
            let units: [Character: Unit] = ["D": .day, "W": .week, "M": .month, "Y": .year]
            guard string.first == "P", let last = string.last, let unit = units[last],
                  let count = Int(string.dropFirst().dropLast()), count > 0 else {
                throw DecodingError.dataCorrupted(
                    DecodingError.Context(codingPath: [], debugDescription: "Not a subscription period: \(string)")
                )
            }
            self.unit = unit
            value = count
        }

        @usableFromInline
        internal init(unit: Unit, value: Int) {
            self.unit = unit
            self.value = value
        }
    }
}

extension Product.SubscriptionPeriod: CustomDebugStringConvertible {
    public var debugDescription: String {
        value == 1 ? "1 \(unit.debugDescription)" : "\(value) \(unit.debugDescription)s"
    }
}

extension Product.SubscriptionPeriod.Unit: CustomDebugStringConvertible {
    public var debugDescription: String {
        switch self {
        case .day: return "day"
        case .week: return "week"
        case .month: return "month"
        case .year: return "year"
        }
    }
}

extension DateComponents {
    public init(subscriptionPeriod period: Product.SubscriptionPeriod) {
        self.init()
        switch period.unit {
        case .day: day = period.value
        case .week: weekOfYear = period.value
        case .month: month = period.value
        case .year: year = period.value
        }
    }
}

extension Product.SubscriptionPeriod: Sendable {}
extension Product.SubscriptionPeriod.Unit: Sendable {}

extension Product.SubscriptionPeriod.Unit {
    @usableFromInline
    internal var dynamicCalendarComponent: Calendar.Component {
        switch self {
        case .day: return .day
        case .week: return .weekOfYear
        case .month: return .month
        case .year: return .year
        }
    }

    @available(iOS 15.0, *)
    @backDeployed(before: iOS 16.0)
    @usableFromInline
    internal var calendarComponent: Calendar.Component {
        if #available(iOS 16.0, *) {
            return dynamicCalendarComponent
        } else {
            switch self {
            case .day: return .day
            case .week: return .weekOfYear
            case .month: return .month
            case .year: return .year
            }
        }
    }
}

extension Product.SubscriptionPeriod {
    @available(iOS 15.0, *)
    @backDeployed(before: iOS 16.0)
    public func dateRange(referenceDate: Date = .now) -> Range<Date> {
        let upperBound: Date! = Calendar(identifier: .gregorian).date(
            byAdding: unit.calendarComponent, value: value, to: referenceDate
        )
        return referenceDate..<upperBound
    }

    @available(iOS 15.0, *)
    @backDeployed(before: iOS 16.0)
    public func formatted<Style: FormatStyle>(
        _ format: Style, referenceDate: Date = .now
    ) -> Style.FormatOutput where Style.FormatInput == Range<Date> {
        format.format(dateRange(referenceDate: referenceDate))
    }

    public func formatted<Style: FormatStyle>(
        _ format: Style, referenceDate: Date = .now
    ) -> Style.FormatOutput where Style.FormatInput == Duration {
        let range = dateRange(referenceDate: referenceDate)
        return format.format(.seconds(range.upperBound.timeIntervalSince(range.lowerBound)))
    }
}

extension Product.SubscriptionPeriod {
    @available(iOS 16.4, *)
    @backDeployed(before: iOS 18.0)
    public static var weekly: Product.SubscriptionPeriod { Self(unit: .week, value: 1) }

    @available(iOS 16.4, *)
    @backDeployed(before: iOS 18.0)
    public static var monthly: Product.SubscriptionPeriod { Self(unit: .month, value: 1) }

    @available(iOS 16.4, *)
    @backDeployed(before: iOS 18.0)
    public static var yearly: Product.SubscriptionPeriod { Self(unit: .year, value: 1) }

    @available(iOS 16.4, *)
    @backDeployed(before: iOS 18.0)
    public static var everyThreeDays: Product.SubscriptionPeriod { Self(unit: .day, value: 3) }

    @available(iOS 16.4, *)
    @backDeployed(before: iOS 18.0)
    public static var everyTwoWeeks: Product.SubscriptionPeriod { Self(unit: .week, value: 2) }

    @available(iOS 16.4, *)
    @backDeployed(before: iOS 18.0)
    public static var everyTwoMonths: Product.SubscriptionPeriod { Self(unit: .month, value: 2) }

    @available(iOS 16.4, *)
    @backDeployed(before: iOS 18.0)
    public static var everyThreeMonths: Product.SubscriptionPeriod { Self(unit: .month, value: 3) }

    @available(iOS 16.4, *)
    @backDeployed(before: iOS 18.0)
    public static var everySixMonths: Product.SubscriptionPeriod { Self(unit: .month, value: 6) }
}

extension Product.SubscriptionPeriod.Unit {
    public struct FormatStyle: Foundation.FormatStyle {
        private var chosenLocale = Locale.autoupdatingCurrent

        init(locale: Locale = .autoupdatingCurrent) { chosenLocale = locale }

        public func format(_ value: Product.SubscriptionPeriod.Unit) -> String {
            value.localizedDescription
        }

        public func locale(_ locale: Locale) -> Product.SubscriptionPeriod.Unit.FormatStyle {
            var changed = self
            changed.chosenLocale = locale
            return changed
        }

        private enum CodingKeys: String, CodingKey {
            case locale
        }

        public func encode(to encoder: any Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encode(chosenLocale, forKey: .locale)
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            chosenLocale = try container.decode(Locale.self, forKey: .locale)
        }
    }

    public func formatted<Style: Foundation.FormatStyle>(
        _ format: Style
    ) -> Style.FormatOutput where Style.FormatInput == Product.SubscriptionPeriod.Unit {
        format.format(self)
    }
}

extension Product.SubscriptionPeriod.Unit: Comparable {
    public static func < (lhs: Product.SubscriptionPeriod.Unit, rhs: Product.SubscriptionPeriod.Unit) -> Bool {
        let order: [Product.SubscriptionPeriod.Unit] = [.day, .week, .month, .year]
        return order.firstIndex(of: lhs)! < order.firstIndex(of: rhs)!
    }
}
