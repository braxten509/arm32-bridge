// Presents Natural Language scores as Swift doubles.
//
// Used by games that classify text or look up neighboring words.
// Uses Objective-C model, embedding, and language recognizer calls.
//
// Main parts, in order: model scores, embeddings, and language scores.

import Foundation

extension NLModel {
    @nonobjc public func predictedLabelHypotheses(
        for string: String, maximumCount maxCount: Int
    ) -> [String: Double] {
        __predictedLabelHypotheses(for: string, maximumCount: maxCount).mapValues { $0.doubleValue }
    }

    @nonobjc public func predictedLabelHypotheses(
        forTokens tokens: [String], maximumCount maxCount: Int
    ) -> [[String: Double]] {
        __predictedLabelHypotheses(forTokens: tokens, maximumCount: maxCount).map { scores in
            scores.mapValues { $0.doubleValue }
        }
    }
}

extension NLEmbedding {
    @nonobjc public func distance(
        between firstString: String, and secondString: String, distanceType: NLDistanceType = .cosine
    ) -> NLDistance {
        __distanceBetweenString(firstString, andString: secondString, distanceType: distanceType)
    }

    @nonobjc public func enumerateNeighbors(
        for string: String, maximumCount maxCount: Int, distanceType: NLDistanceType = .cosine,
        using block: (String, NLDistance) -> Bool
    ) {
        withoutActuallyEscaping(block) { callback in
            __enumerateNeighbors(for: string, maximumCount: maxCount, distanceType: distanceType) {
                neighbor, distance, stop in
                stop.pointee = ObjCBool(!callback(neighbor, distance))
            }
        }
    }

    @nonobjc public func neighbors(
        for string: String, maximumCount maxCount: Int, distanceType: NLDistanceType = .cosine
    ) -> [(String, NLDistance)] {
        var result: [(String, NLDistance)] = []
        enumerateNeighbors(for: string, maximumCount: maxCount, distanceType: distanceType) { word, distance in
            result.append((word, distance))
            return true
        }
        return result
    }

    @nonobjc public func enumerateNeighbors(
        for vector: [Double], maximumCount maxCount: Int, distanceType: NLDistanceType = .cosine,
        using block: (String, NLDistance) -> Bool
    ) {
        withoutActuallyEscaping(block) { callback in
            let numbers = vector.map { NSNumber(value: $0) }
            __enumerateNeighbors(forVector: numbers, maximumCount: maxCount, distanceType: distanceType) {
                neighbor, distance, stop in
                stop.pointee = ObjCBool(!callback(neighbor, distance))
            }
        }
    }

    @nonobjc public func neighbors(
        for vector: [Double], maximumCount maxCount: Int, distanceType: NLDistanceType = .cosine
    ) -> [(String, NLDistance)] {
        var result: [(String, NLDistance)] = []
        enumerateNeighbors(for: vector, maximumCount: maxCount, distanceType: distanceType) { word, distance in
            result.append((word, distance))
            return true
        }
        return result
    }

    @nonobjc public func vector(for string: String) -> [Double]? {
        __vector(for: string)?.map { $0.doubleValue }
    }

    @nonobjc public class func write(
        _ dictionary: [String: [Double]], language: NLLanguage?, revision: Int, to url: URL
    ) throws {
        let boxed = dictionary.mapValues { values in values.map { NSNumber(value: $0) } }
        try __write(for: boxed, language: language, revision: revision, to: url)
    }
}

extension NLLanguageRecognizer {
    @nonobjc public var languageHints: [NLLanguage: Double] {
        get { __languageHints.mapValues { $0.doubleValue } }
        set { __languageHints = newValue.mapValues { NSNumber(value: $0) } }
    }

    @nonobjc public func languageHypotheses(withMaximum maxHypotheses: Int) -> [NLLanguage: Double] {
        __languageHypotheses(withMaximum: maxHypotheses).mapValues { $0.doubleValue }
    }
}
