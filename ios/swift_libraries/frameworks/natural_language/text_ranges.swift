// Converts Swift string indices to the ranges used by Natural Language.
//
// Used by games that tokenize or tag text.
// Uses the Objective-C tokenizer and tagger.
//
// Main parts, in order: tokenizer ranges, tagger ranges, and contextual vectors.

@_exported import NaturalLanguage
import Foundation

extension NLTokenizer {
    @nonobjc public func tokenRange(at index: String.Index) -> Range<String.Index> {
        guard let text = string else { return index..<index }
        let result = __tokenRange(at: index.utf16Offset(in: text))
        return Range(result, in: text) ?? index..<index
    }

    @nonobjc public func tokenRange(for range: Range<String.Index>) -> Range<String.Index> {
        let start = range.lowerBound
        guard let text = string else { return start..<start }
        let result = __tokenRange(for: NSRange(range, in: text))
        return Range(result, in: text) ?? start..<start
    }

    @nonobjc public func enumerateTokens(
        in range: Range<String.Index>,
        using block: (Range<String.Index>, Attributes) -> Bool
    ) {
        guard let text = string else { return }
        withoutActuallyEscaping(block) { callback in
            __enumerateTokens(in: NSRange(range, in: text)) {
                token, attributes, stop in
                if let token = Range(token, in: text) {
                    stop.pointee = ObjCBool(!callback(token, attributes))
                }
            }
        }
    }

    @nonobjc public func tokens(
        for range: Range<String.Index>
    ) -> [Range<String.Index>] {
        var result: [Range<String.Index>] = []
        enumerateTokens(in: range) { token, _ in
            result.append(token)
            return true
        }
        return result
    }
}

extension NLTagger {
    @nonobjc public func tokenRange(at index: String.Index, unit: NLTokenUnit) -> Range<String.Index> {
        guard let text = string else { return index..<index }
        let result = __tokenRange(at: index.utf16Offset(in: text), unit: unit)
        return Range(result, in: text) ?? index..<index
    }

    @nonobjc public func tokenRange(for range: Range<String.Index>, unit: NLTokenUnit) -> Range<String.Index> {
        let start = range.lowerBound
        guard let text = string else { return start..<start }
        let result = __tokenRange(for: NSRange(range, in: text), unit: unit)
        return Range(result, in: text) ?? start..<start
    }

    @nonobjc public func tag(
        at index: String.Index, unit: NLTokenUnit, scheme: NLTagScheme
    ) -> (NLTag?, Range<String.Index>) {
        guard let text = string else { return (nil, index..<index) }
        var token = NSRange(location: NSNotFound, length: 0)
        let tag = __tag(at: index.utf16Offset(in: text), unit: unit, scheme: scheme, tokenRange: &token)
        return (tag, Range(token, in: text) ?? index..<index)
    }

    @nonobjc public func tagHypotheses(
        at index: String.Index, unit: NLTokenUnit, scheme: NLTagScheme, maximumCount: Int
    ) -> ([String: Double], Range<String.Index>) {
        guard let text = string else { return ([:], index..<index) }
        var token = NSRange(location: NSNotFound, length: 0)
        let values = __tagHypotheses(at: index.utf16Offset(in: text), unit: unit, scheme: scheme,
                                     maximumCount: maximumCount, tokenRange: &token)
        var scores: [String: Double] = [:]
        for (tag, score) in values { scores[tag.rawValue] = score.doubleValue }
        return (scores, Range(token, in: text) ?? index..<index)
    }

    @nonobjc public func setLanguage(_ language: NLLanguage, range: Range<String.Index>) {
        guard let text = string else { return }
        __setLanguage(language, range: NSRange(range, in: text))
    }

    @nonobjc public func setOrthography(_ orthography: NSOrthography, range: Range<String.Index>) {
        guard let text = string else { return }
        __setOrthography(orthography, range: NSRange(range, in: text))
    }

    @nonobjc public func enumerateTags(
        in range: Range<String.Index>, unit: NLTokenUnit, scheme: NLTagScheme, options: Options = [],
        using block: (NLTag?, Range<String.Index>) -> Bool
    ) {
        guard let text = string else { return }
        withoutActuallyEscaping(block) { callback in
            __enumerateTags(in: NSRange(range, in: text), unit: unit, scheme: scheme, options: options) {
                tag, token, stop in
                if let token = Range(token, in: text) {
                    stop.pointee = ObjCBool(!callback(tag, token))
                }
            }
        }
    }

    @nonobjc public func tags(
        in range: Range<String.Index>, unit: NLTokenUnit, scheme: NLTagScheme, options: Options = []
    ) -> [(NLTag?, Range<String.Index>)] {
        var result: [(NLTag?, Range<String.Index>)] = []
        enumerateTags(in: range, unit: unit, scheme: scheme, options: options) { tag, token in
            result.append((tag, token))
            return true
        }
        return result
    }
}

extension NLContextualEmbeddingResult {
    @nonobjc public func tokenVector(at index: String.Index) -> ([Double], Range<String.Index>)? {
        var token = NSRange(location: NSNotFound, length: 0)
        guard let values = __tokenVector(at: index.utf16Offset(in: string), tokenRange: &token),
              let range = Range(token, in: string) else { return nil }
        return (values.map { $0.doubleValue }, range)
    }

    @nonobjc public func enumerateTokenVectors(
        in range: Range<String.Index>, using block: ([Double], Range<String.Index>) -> Bool
    ) {
        let text = string
        withoutActuallyEscaping(block) { callback in
            __enumerateTokenVectors(in: NSRange(range, in: text)) { values, token, stop in
                if let token = Range(token, in: text) {
                    stop.pointee = ObjCBool(!callback(values.map { $0.doubleValue }, token))
                }
            }
        }
    }
}
