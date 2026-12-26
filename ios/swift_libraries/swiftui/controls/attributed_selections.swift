// Turns selected ranges of rich text into those of UIKit's text views, and back.
//
// Used by the attributed text editor. Uses `AttributedTextSelection` and Foundation's string positions.
//
// Main parts, in order: a selection as UIKit's range, and UIKit's range as a selection.

import Foundation

extension AttributedTextSelection {
    func nativeRange(in text: AttributedString) -> NSRange? {
        let plain = String(text.characters)
        switch indices(in: text) {
        case let .insertionPoint(point):
            guard let start = String.Index(point, within: plain) else { return nil }
            return NSRange(start..<start, in: plain)
        case let .ranges(ranges):
            guard let range = ranges.ranges.first, let lower = String.Index(range.lowerBound, within: plain),
                  let upper = String.Index(range.upperBound, within: plain) else { return nil }
            return NSRange(lower..<upper, in: plain)
        }
    }
}

func attributedSelection(_ range: NSRange, text: AttributedString) -> AttributedTextSelection {
    let plain = String(text.characters)
    guard let selection = Range(range, in: plain),
          let start = AttributedString.Index(selection.lowerBound, within: text),
          let end = AttributedString.Index(selection.upperBound, within: text) else {
        return AttributedTextSelection()
    }
    return AttributedTextSelection(range: start..<end)
}
