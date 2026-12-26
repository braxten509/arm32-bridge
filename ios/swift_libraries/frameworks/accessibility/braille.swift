// Turning text into braille and back.
//
// Used by games.
// Uses the Objective-C classes of the same names.
//
// Main parts, in order: a table's language, and finding a letter's place in the result.

@_exported import Accessibility
import Foundation

extension AXBrailleTable {
    public var language: Locale.Language { Locale.Language(identifier: __language) }
}

extension AXBrailleTranslationResult {
    /// The place in the text that was put in for a place in the result.
    public func inputIndex(forResultIndex resultIndex: String.Index) -> String.Index? {
        let place = resultString.utf16.distance(from: resultString.startIndex, to: resultIndex)
        guard __locationMap.indices.contains(place) else { return nil }
        return String.Index(utf16Offset: __locationMap[place].intValue, in: "")
    }
}
