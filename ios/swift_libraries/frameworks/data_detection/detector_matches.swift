// The call that looks through a string and hands out what it found.
//
// Used by apps.
// Uses the finders of this folder.
//
// Main parts, in order: running the finders, settling overlaps, and the string's method.

import Foundation

extension DataDetector {
    static func find(_ types: MatchType, in text: NSString, options: Options) -> [FoundPiece] {
        let region = options.documentRegion
        // The order decides who wins when two kinds claim the same letters: the surest shapes first.
        let finders: [(MatchType, () -> [FoundPiece])] = [
            (.paymentIdentifier, { TextPatterns.paymentIdentifiers(in: text) }),
            (.emailAddress, { TextPatterns.emailAddresses(in: text) }),
            (.link, { TextPatterns.links(in: text) }),
            (.shipmentTrackingNumber, { TextPatterns.shipmentTrackingNumbers(in: text) }),
            (.postalAddress, { TextPatterns.postalAddresses(in: text, region: region) }),
            (.calendarEvent, { DatePatterns(options: options).find(in: text) }),
            (.moneyAmount, { TextPatterns.moneyAmounts(in: text, region: region) }),
            (.measurement, { MeasurementUnits.find(in: text) }),
            (.flightNumber, { TextPatterns.flightNumbers(in: text) }),
            (.phoneNumber, { TextPatterns.phoneNumbers(in: text) }),
        ]
        var taken: [FoundPiece] = []
        for (type, finder) in finders where types.contains(type) {
            for piece in finder() where !taken.contains(where: {
                NSIntersectionRange($0.place, piece.place).length > 0
            }) {
                taken.append(piece)
            }
        }
        return taken.sorted { $0.place.location < $1.place.location }
    }

    /// The finds with where they are, for the kit that marks them in a view's text.
    @_spi(Kits) public static func kitFind(
        _ types: MatchType, in text: NSString, options: Options
    ) -> [(place: NSRange, details: Match.SemanticDetails, style: Match.HighlightStyle)] {
        return find(types, in: text, options: options).map { ($0.place, $0.details, style(of: $0.details)) }
    }

    static func style(of details: Match.SemanticDetails) -> Match.HighlightStyle {
        switch details {
        case .link, .emailAddress, .phoneNumber, .postalAddress: .url
        case .measurement, .moneyAmount: .hidden
        case .calendarEvent, .flightNumber, .shipmentTrackingNumber, .paymentIdentifier: .regular
        }
    }
}

extension StringProtocol {
    public func dataDetectorMatches(
        _ types: DataDetector.MatchType = .all, options: DataDetector.Options = DataDetector.Options()
    ) -> some AsyncSequence<DataDetector.Match, Never> {
        let text = String(self)
        let matches = DataDetector.find(types, in: text as NSString, options: options).map { piece in
            let start = piece.place.location
            let end = start + piece.place.length
            let lower = utf16.index(startIndex, offsetBy: start)
            let upper = utf16.index(startIndex, offsetBy: end)
            return DataDetector.Match(
                range: lower..<upper, offsets: start..<end, style: DataDetector.style(of: piece.details),
                details: piece.details)
        }
        return AsyncStream<DataDetector.Match> { continuation in
            for match in matches {
                continuation.yield(match)
            }
            continuation.finish()
        }
    }
}
