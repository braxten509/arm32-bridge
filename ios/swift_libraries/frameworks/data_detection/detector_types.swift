// What data detection looks for, how it is told about a document, and what it finds.
//
// Used by apps that turn addresses, dates or amounts in text into links.
// Uses Foundation's values and units; the finding itself is in the other files of this folder.
//
// Main parts, in order: the kinds, the options, a match with its details, then coding.

@_exported import DataDetection
import Foundation

public enum DataDetector {
    public struct MatchType: OptionSet, Sendable {
        public let rawValue: UInt64

        public init(rawValue: UInt64) {
            self.rawValue = rawValue
        }

        public static let link = DataDetector.MatchType(rawValue: 1 << 0)
        public static let emailAddress = DataDetector.MatchType(rawValue: 1 << 1)
        public static let phoneNumber = DataDetector.MatchType(rawValue: 1 << 2)
        public static let postalAddress = DataDetector.MatchType(rawValue: 1 << 3)
        public static let calendarEvent = DataDetector.MatchType(rawValue: 1 << 4)
        public static let moneyAmount = DataDetector.MatchType(rawValue: 1 << 5)
        public static let measurement = DataDetector.MatchType(rawValue: 1 << 6)
        public static let flightNumber = DataDetector.MatchType(rawValue: 1 << 7)
        public static let shipmentTrackingNumber = DataDetector.MatchType(rawValue: 1 << 8)
        public static let paymentIdentifier = DataDetector.MatchType(rawValue: 1 << 9)
        public static let all = DataDetector.MatchType(rawValue: (1 << 10) - 1)
    }

    public struct Options: Sendable {
        public var documentDate: Date?
        public var documentTimeZone: TimeZone?
        public var documentLanguageCode: Locale.LanguageCode?
        public var documentRegion: Locale.Region?

        public init() {}
    }

    public struct Match: Sendable {
        public enum HighlightStyle: Sendable {
            case hidden
            case url
            case regular
        }

        public enum SemanticDetails: Sendable {
            public struct Link: Sendable {
                public let url: URL
            }

            public struct EmailAddress: Sendable {
                public let emailAddress: String
                public let label: String?
            }

            public struct PhoneNumber: Sendable {
                public let phoneNumber: String
                public let label: String?
            }

            public struct PostalAddress: Sendable {
                public let fullAddress: String
                public let street: String?
                public let city: String?
                public let state: String?
                public let postalCode: String?
                public let region: String?
                public let regionCode: Locale.Region?
                public let label: String?
            }

            public struct CalendarEvent: Sendable {
                public let allDay: Bool
                public let startDate: Date?
                public let startTimeZone: TimeZone?
                public let endDate: Date?
                public let endTimeZone: TimeZone?
            }

            public struct MoneyAmount: Sendable {
                public let currency: Locale.Currency
                public let amount: Decimal
            }

            public struct FlightNumber: Sendable {
                public let airlineCode: String
                public let flightNumber: Int
            }

            public struct ShipmentTrackingNumber: Sendable {
                public let carrier: String
                public let trackingNumber: String
                public let trackingURL: URL?
            }

            public struct Measurement: Sendable {
                public let value: Double
                public let possibleDimensions: [Dimension]

                public func measurement<D>(in dimension: D) -> Foundation.Measurement<D> where D: Dimension {
                    let fitting = possibleDimensions.first { type(of: $0) == type(of: dimension) }
                    guard let source = fitting as? D else {
                        return Foundation.Measurement(value: value, unit: dimension)
                    }
                    return Foundation.Measurement(value: value, unit: source).converted(to: dimension)
                }
            }

            public struct PaymentIdentifier: Sendable {
                public enum PaymentSystem: Sendable {
                    case unifiedPaymentsInterface
                }

                public let identifier: String
                public let type: DataDetector.Match.SemanticDetails.PaymentIdentifier.PaymentSystem
            }

            case link(DataDetector.Match.SemanticDetails.Link)
            case emailAddress(DataDetector.Match.SemanticDetails.EmailAddress)
            case phoneNumber(DataDetector.Match.SemanticDetails.PhoneNumber)
            case postalAddress(DataDetector.Match.SemanticDetails.PostalAddress)
            case calendarEvent(DataDetector.Match.SemanticDetails.CalendarEvent)
            case moneyAmount(DataDetector.Match.SemanticDetails.MoneyAmount)
            case flightNumber(DataDetector.Match.SemanticDetails.FlightNumber)
            case shipmentTrackingNumber(DataDetector.Match.SemanticDetails.ShipmentTrackingNumber)
            case measurement(DataDetector.Match.SemanticDetails.Measurement)
            case paymentIdentifier(DataDetector.Match.SemanticDetails.PaymentIdentifier)
        }

        public let range: Range<String.Index>?
        public let preferredHighlightStyle: DataDetector.Match.HighlightStyle
        public let details: DataDetector.Match.SemanticDetails
        /// The range as UTF-16 positions, which can be saved, unlike string positions.
        let offsets: Range<Int>?

        init(
            range: Range<String.Index>?, offsets: Range<Int>?, style: HighlightStyle, details: SemanticDetails
        ) {
            self.range = range
            self.offsets = offsets
            preferredHighlightStyle = style
            self.details = details
        }
    }
}

extension DataDetector.Match.HighlightStyle: Codable, Hashable {}
extension DataDetector.Match.SemanticDetails: Codable, Hashable {}
extension DataDetector.Match.SemanticDetails.CalendarEvent: Codable, Hashable {}
extension DataDetector.Match.SemanticDetails.EmailAddress: Codable, Hashable {}
extension DataDetector.Match.SemanticDetails.FlightNumber: Codable, Hashable {}
extension DataDetector.Match.SemanticDetails.Link: Codable, Hashable {}
extension DataDetector.Match.SemanticDetails.MoneyAmount: Codable, Hashable {}
extension DataDetector.Match.SemanticDetails.PaymentIdentifier.PaymentSystem: Codable, Hashable {}
extension DataDetector.Match.SemanticDetails.PaymentIdentifier: Codable, Hashable {}
extension DataDetector.Match.SemanticDetails.PhoneNumber: Codable, Hashable {}
extension DataDetector.Match.SemanticDetails.PostalAddress: Codable, Hashable {}
extension DataDetector.Match.SemanticDetails.ShipmentTrackingNumber: Codable, Hashable {}
extension DataDetector.MatchType: Codable, Hashable {}
extension DataDetector.Options: Codable, Hashable {}

extension DataDetector.Match.SemanticDetails.Measurement: Codable, Hashable {
    private enum CodingKeys: String, CodingKey {
        case value
        case possibleDimensions
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        value = try container.decode(Double.self, forKey: .value)
        let symbols = try container.decode([String].self, forKey: .possibleDimensions)
        possibleDimensions = symbols.compactMap { MeasurementUnits.unit(withSymbol: $0) }
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(value, forKey: .value)
        try container.encode(possibleDimensions.map(\.symbol), forKey: .possibleDimensions)
    }

    public static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.value == rhs.value && lhs.possibleDimensions.map(\.symbol) == rhs.possibleDimensions.map(\.symbol)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(value)
        hasher.combine(possibleDimensions.map(\.symbol))
    }
}

extension DataDetector.Match: Codable, Hashable {
    private enum CodingKeys: String, CodingKey {
        case rangeStart
        case rangeEnd
        case preferredHighlightStyle
        case details
    }

    public static func == (lhs: DataDetector.Match, rhs: DataDetector.Match) -> Bool {
        lhs.offsets == rhs.offsets && lhs.preferredHighlightStyle == rhs.preferredHighlightStyle
            && lhs.details == rhs.details
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(offsets)
        hasher.combine(preferredHighlightStyle)
        hasher.combine(details)
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let start = try container.decodeIfPresent(Int.self, forKey: .rangeStart)
        let end = try container.decodeIfPresent(Int.self, forKey: .rangeEnd)
        if let start, let end, start >= 0, start <= end {
            let blank = String(repeating: " ", count: end)
            offsets = start..<end
            range = String.Index(utf16Offset: start, in: blank)..<String.Index(utf16Offset: end, in: blank)
        } else {
            offsets = nil
            range = nil
        }
        preferredHighlightStyle = try container.decode(HighlightStyle.self, forKey: .preferredHighlightStyle)
        details = try container.decode(SemanticDetails.self, forKey: .details)
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encodeIfPresent(offsets?.lowerBound, forKey: .rangeStart)
        try container.encodeIfPresent(offsets?.upperBound, forKey: .rangeEnd)
        try container.encode(preferredHighlightStyle, forKey: .preferredHighlightStyle)
        try container.encode(details, forKey: .details)
    }
}
