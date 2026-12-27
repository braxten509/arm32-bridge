// Finding links, addresses, numbers and codes in text by their written shape.
//
// Used by the matching entry point of this folder.
// Uses Foundation's regular expressions.
//
// Main parts, in order: a found piece, the pattern helper, then one finder for each kind.

import Foundation

struct FoundPiece {
    let place: NSRange
    let details: DataDetector.Match.SemanticDetails
}

struct Captures {
    let text: NSString
    let result: NSTextCheckingResult

    subscript(group: Int) -> String? {
        let place = result.range(at: group)
        return place.location == NSNotFound ? nil : text.substring(with: place)
    }
}

enum TextPatterns {
    static func search(
        _ pattern: String, in text: NSString, ignoringCase: Bool = false,
        _ read: (Captures) -> DataDetector.Match.SemanticDetails?
    ) -> [FoundPiece] {
        let options: NSRegularExpression.Options = ignoringCase ? [.caseInsensitive] : []
        guard let expression = try? NSRegularExpression(pattern: pattern, options: options) else { return [] }
        let whole = NSRange(location: 0, length: text.length)
        return expression.matches(in: text as String, options: [], range: whole).compactMap { result in
            read(Captures(text: text, result: result)).map { FoundPiece(place: result.range, details: $0) }
        }
    }

    private static let paymentHandles =
        "upi|ybl|okaxis|okhdfcbank|okicici|oksbi|paytm|apl|ibl|axl|icici|sbi|hdfcbank"

    static func paymentIdentifiers(in text: NSString) -> [FoundPiece] {
        let pattern = "(?<![\\w.@-])[A-Za-z0-9._-]{2,}@(?:\(paymentHandles))(?![\\w.-])"
        return search(pattern, in: text) { found in
            found[0].map { .paymentIdentifier(.init(identifier: $0, type: .unifiedPaymentsInterface)) }
        }
    }

    static func emailAddresses(in text: NSString) -> [FoundPiece] {
        let pattern = "(?<![\\w.%+-])[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\\.[A-Za-z0-9-]+)*\\.[A-Za-z]{2,}"
        return search(pattern, in: text) { found in
            found[0].map { .emailAddress(.init(emailAddress: $0, label: nil)) }
        }
    }

    static func links(in text: NSString) -> [FoundPiece] {
        let endings = "com|org|net|edu|gov|io|co|app|dev|info|biz|me|ai|gg|tv|uk|de|fr|jp|cn|ru|br|in|au|ca|us"
        // The last character class keeps a sentence's closing punctuation out of the link.
        let tail = "(?:[^\\s<>\"]*[^\\s<>\".,;:!?)\\]'])?"
        let pattern = "(?<![\\w@.-])(?:(?:https?|ftp)://\(tail)"
            + "|(?:[a-z0-9-]+\\.)+(?:\(endings))(?![\\w@-])(?:/\(tail))?)"
        return search(pattern, in: text, ignoringCase: true) { found in
            guard let written = found[0] else { return nil }
            let complete = written.contains("://") ? written : "http://" + written
            return URL(string: complete).map { .link(.init(url: $0)) }
        }
    }

    static func phoneNumbers(in text: NSString) -> [FoundPiece] {
        let pattern = "(?<![\\w+.-])(?:"
            + "(?:\\+?\\d{1,3}[ .-]?)?(?:\\(\\d{2,4}\\)[ .-]?|\\d{3}[ .-])\\d{3}[ .-]?\\d{4}"
            + "|\\+\\d{1,3}(?:[ .-]?\\d{2,4}){2,4}"
            + "|\\d{3}-\\d{4}"
            + ")(?![\\w-])"
        return search(pattern, in: text) { found in
            guard let written = found[0], written.filter(\.isNumber).count >= 7 else { return nil }
            return .phoneNumber(.init(phoneNumber: written, label: nil))
        }
    }

    static func postalAddresses(in text: NSString, region: Locale.Region?) -> [FoundPiece] {
        let streets = "Street|St|Avenue|Ave|Road|Rd|Boulevard|Blvd|Lane|Ln|Drive|Dr|Way|Court|Ct|Place|Pl|Square"
            + "|Sq|Parkway|Pkwy|Highway|Hwy|Loop|Circle|Cir|Terrace"
        let pattern = "(?<![\\w-])(\\d{1,6}[ ]+(?:[A-Z0-9][A-Za-z0-9'.]*[ ]+){0,4}?(?:\(streets))\\b\\.?)"
            + "(?:,?\\s+([A-Z][A-Za-z'.]*(?:[ ][A-Z][A-Za-z'.]*)*),\\s*([A-Z]{2})\\b(?:\\s+(\\d{5}(?:-\\d{4})?))?)?"
            + "(?:,?\\s*(USA|United States))?"
        return search(pattern, in: text) { found in
            guard let full = found[0], let street = found[1] else { return nil }
            let state = found[3]
            let isAmerican = found[5] != nil || (state != nil && found[4] != nil)
            return .postalAddress(.init(
                fullAddress: full, street: street, city: found[2], state: state, postalCode: found[4],
                region: found[5], regionCode: isAmerican ? .unitedStates : region, label: nil))
        }
    }

    static func flightNumbers(in text: NSString) -> [FoundPiece] {
        let airlines = "AA|UA|DL|WN|B6|AS|NK|F9|BA|LH|AF|KL|EK|QR|SQ|CX|NH|JL|AC|IB|LX|OS|SK|AY|TK|EY|QF|NZ|VS"
            + "|FR|U2|W6|CA|MU|CZ|AI|KE|OZ|TG|MH|GA|LA|AM|CM|AV"
        let pattern = "(?<![\\w-])(?:(?:[Ff]light\\s+)([A-Z][A-Z0-9])|(\(airlines)))[ ]?(\\d{1,4})(?![\\w-])"
        return search(pattern, in: text) { found in
            guard let airline = found[1] ?? found[2], let number = found[3].flatMap({ Int($0) }) else { return nil }
            return .flightNumber(.init(airlineCode: airline, flightNumber: number))
        }
    }

    static func shipmentTrackingNumbers(in text: NSString) -> [FoundPiece] {
        func shipment(_ carrier: String, _ number: String, _ page: String) -> DataDetector.Match.SemanticDetails {
            .shipmentTrackingNumber(
                .init(carrier: carrier, trackingNumber: number, trackingURL: URL(string: page + number)))
        }
        var found = search("(?<![\\w])1Z[0-9A-Z]{16}(?![\\w])", in: text) { piece in
            piece[0].map { shipment("UPS", $0, "https://www.ups.com/track?tracknum=") }
        }
        found += search("(?<![\\w])9[1-5]\\d{18,20}(?![\\w])", in: text) { piece in
            piece[0].map { shipment("USPS", $0, "https://tools.usps.com/go/TrackConfirmAction?tLabels=") }
        }
        // Plain digit runs only count as parcels when the carrier is named just before them.
        found += search("(?i)(?<=fedex[ #:])(?:\\d{15}|\\d{12})(?![\\w])", in: text) { piece in
            piece[0].map { shipment("FedEx", $0, "https://www.fedex.com/fedextrack/?trknbr=") }
        }
        found += search("(?i)(?<=dhl[ #:])\\d{10}(?![\\w])", in: text) { piece in
            piece[0].map { shipment("DHL", $0, "https://www.dhl.com/en/express/tracking.html?AWB=") }
        }
        return found
    }

    static func moneyAmounts(in text: NSString, region: Locale.Region?) -> [FoundPiece] {
        let number = "\\d{1,3}(?:,\\d{3})+(?:\\.\\d+)?|\\d+(?:\\.\\d+)?"
        let codes = "USD|EUR|GBP|JPY|CHF|CAD|AUD|CNY|INR"
        let dollar = region.flatMap { Locale(identifier: "en_\($0.identifier)").currency?.identifier } ?? "USD"
        let symbols = ["$": dollar, "€": "EUR", "£": "GBP", "¥": "JPY", "₹": "INR"]
        let pattern = "(?<![\\w])(?:([$€£¥₹])[ ]?(\(number))|(\(codes))[ ]?(\(number))"
            + "|(\(number))[ ]?(€|(?:\(codes))(?![\\w])))"
        return search(pattern, in: text) { found in
            guard let digits = found[2] ?? found[4] ?? found[5],
                  let mark = found[1] ?? found[3] ?? found[6],
                  let amount = Decimal(string: digits.replacingOccurrences(of: ",", with: ""))
            else { return nil }
            return .moneyAmount(.init(currency: Locale.Currency(symbols[mark] ?? mark), amount: amount))
        }
    }
}
