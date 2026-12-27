// Searches and replaces the text of a text view.
//
// Used by the system's find panel on a text view.
// Uses the text view's own text positions and editing calls.
//
// Main parts, in order: finding ranges, comparing and marking them, and replacing.

import Foundation

@objc private protocol TextViewMarking {
    @objc(_decorateFoundRange:style:)
    func markFound(_ range: NSRange, style: Int)
}

/// The places in `text` that a search for `query` finds under `options`.
@MainActor private func matches(of query: String, in text: String, options: UITextSearchOptions) -> [NSRange] {
    let whole = text as NSString
    guard !query.isEmpty else { return [] }
    var found: [NSRange] = []
    var rest = NSRange(location: 0, length: whole.length)
    let letters = CharacterSet.alphanumerics
    func isLetter(_ position: Int) -> Bool {
        guard position >= 0, position < whole.length, let scalar = Unicode.Scalar(whole.character(at: position)) else {
            return false
        }
        return letters.contains(scalar)
    }
    while rest.length > 0 {
        let match = whole.range(of: query, options: options.stringCompareOptions, range: rest)
        if match.location == NSNotFound || match.length == 0 { break }
        let startsWord = !isLetter(match.location - 1)
        let endsWord = !isLetter(match.location + match.length)
        switch options.wordMatchMethod {
        case .startsWith: if startsWord { found.append(match) }
        case .fullWord: if startsWord && endsWord { found.append(match) }
        default: found.append(match)
        }
        let next = match.location + match.length
        rest = NSRange(location: next, length: whole.length - next)
    }
    return found
}

extension UITextView: UITextSearching {
    public typealias DocumentIdentifier = AnyHashable?

    private func textRange(_ range: NSRange) -> UITextRange? {
        guard let start = position(from: beginningOfDocument, offset: range.location),
              let end = position(from: start, offset: range.length) else { return nil }
        return textRange(from: start, to: end)
    }

    private func numbers(_ range: UITextRange) -> NSRange {
        NSRange(
            location: offset(from: beginningOfDocument, to: range.start),
            length: offset(from: range.start, to: range.end))
    }

    @MainActor @preconcurrency public func compare(
        _ foundRange: UITextRange, toRange: UITextRange, document: AnyHashable??
    ) -> ComparisonResult {
        let first = numbers(foundRange).location
        let second = numbers(toRange).location
        if first == second { return .orderedSame }
        return first < second ? .orderedAscending : .orderedDescending
    }

    @MainActor @preconcurrency public func performTextSearch(
        queryString: String, options: UITextSearchOptions,
        resultAggregator: UITextSearchAggregator<AnyHashable?>
    ) {
        for match in matches(of: queryString, in: text ?? "", options: options) {
            if let range = textRange(match) {
                resultAggregator.foundRange(range, searchString: queryString, document: nil)
            }
        }
        resultAggregator.finishedSearching()
    }

    @MainActor @preconcurrency public func decorate(
        foundTextRange: UITextRange, document: AnyHashable??, usingStyle: UITextSearchFoundTextStyle
    ) {
        guard responds(to: Selector(("_decorateFoundRange:style:"))) else { return }
        unsafeBitCast(self, to: TextViewMarking.self).markFound(numbers(foundTextRange), style: usingStyle.rawValue)
    }

    @MainActor @preconcurrency public func shouldReplace(
        foundTextRange: UITextRange, document: UITextView.DocumentIdentifier?, withText text: String
    ) -> Bool {
        isEditable
    }

    @MainActor @preconcurrency public func replace(
        foundTextRange: UITextRange, document: UITextView.DocumentIdentifier?, withText text: String
    ) {
        if isEditable { replace(foundTextRange, withText: text) }
    }

    @MainActor @preconcurrency public func replaceAll(
        queryString: String, options: UITextSearchOptions, withText text: String
    ) {
        guard isEditable else { return }
        for match in matches(of: queryString, in: self.text ?? "", options: options).reversed() {
            if let range = textRange(match) { replace(range, withText: text) }
        }
    }

    @MainActor @preconcurrency public func willHighlight(foundTextRange: UITextRange, document: AnyHashable??) {}

    @MainActor @preconcurrency public func scrollRangeToVisible(_ range: UITextRange, inDocument: AnyHashable??) {
        scrollRangeToVisible(numbers(range))
    }
}
