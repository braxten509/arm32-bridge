// Turns what data detection finds in a view's text into links the player can tap.
//
// Used by programs that show addresses, numbers or web pages inside their text.
// Uses the finders of the DataDetection layer and a hook of SwiftUI's `Text`.
//
// Main parts, in order: the modifier, marking a string, and the address each kind of find opens.

@_exported import DataDetection
@_spi(Kits) import DataDetection
import Foundation
@_spi(Kits) import SwiftUI
import UIKit

extension View {
    nonisolated public func dataDetection(
        _ types: DataDetector.MatchType = .all, options: DataDetector.Options = .init()
    ) -> some View {
        return environment(\.kitTextMarker) { words in marked(words, types, options) }
    }
}

/// `words` with each find colored, underlined and, where there is something to open, linked.
private func marked(
    _ words: NSAttributedString, _ types: DataDetector.MatchType, _ options: DataDetector.Options
) -> NSAttributedString {
    let answer = NSMutableAttributedString(attributedString: words)
    let text = words.string as NSString
    for found in DataDetector.kitFind(types, in: text, options: options) {
        // Amounts and measures are found but not highlighted, as on an iPhone.
        if found.style == .hidden { continue }
        answer.addAttribute(.underlineStyle, value: NSUnderlineStyle.single.rawValue, range: found.place)
        let part = text.substring(with: found.place)
        guard let address = opened(found.details, part) else { continue }
        answer.addAttribute(.link, value: address, range: found.place)
        answer.addAttribute(.foregroundColor, value: UIColor.tintColor, range: found.place)
    }
    return answer
}

private func opened(_ details: DataDetector.Match.SemanticDetails, _ part: String) -> URL? {
    switch details {
    case .link(let link):
        return link.url
    case .emailAddress(let mail):
        return URL(string: "mailto:" + mail.emailAddress)
    case .phoneNumber(let phone):
        return URL(string: "tel:" + phone.phoneNumber.filter { "+0123456789*#".contains($0) })
    case .postalAddress(let address):
        var page = URLComponents(string: "https://maps.apple.com/")
        page?.queryItems = [URLQueryItem(name: "address", value: address.fullAddress)]
        return page?.url
    case .shipmentTrackingNumber(let parcel):
        return parcel.trackingURL
    default:
        return nil
    }
}
