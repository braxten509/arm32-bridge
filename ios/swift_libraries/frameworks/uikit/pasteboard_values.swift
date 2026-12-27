// Says what a pasteboard holds without handing the program its text.
//
// Used by programs that offer a paste button only when the content fits.
// Uses the pasteboard's strings, and asks the Objective-C side for matches such as addresses.
//
// Main parts, in order: the detected values, their key paths, and reading one item's text.

import Foundation
import DataDetection

extension UIPasteboard {
    public struct DetectedValues {
        public fileprivate(set) var patterns: Set<PartialKeyPath<UIPasteboard.DetectedValues>> = []
        public fileprivate(set) var probableWebURL: String = ""
        public fileprivate(set) var probableWebSearch: String = ""
        public fileprivate(set) var number: Double?
        public fileprivate(set) var links: [DataDetection.DDMatchLink] = []
        public fileprivate(set) var phoneNumbers: [DataDetection.DDMatchPhoneNumber] = []
        public fileprivate(set) var emailAddresses: [DataDetection.DDMatchEmailAddress] = []
        public fileprivate(set) var postalAddresses: [DataDetection.DDMatchPostalAddress] = []
        public fileprivate(set) var calendarEvents: [DataDetection.DDMatchCalendarEvent] = []
        public fileprivate(set) var shipmentTrackingNumbers: [DataDetection.DDMatchShipmentTrackingNumber] = []
        public fileprivate(set) var flightNumbers: [DataDetection.DDMatchFlightNumber] = []
        public fileprivate(set) var moneyAmounts: [DataDetection.DDMatchMoneyAmount] = []
    }
}

private func keyPathNames() -> [(PartialKeyPath<UIPasteboard.DetectedValues>, UIPasteboard.DetectionPattern)] {
    [
        (\.probableWebURL, .probableWebURL), (\.probableWebSearch, .probableWebSearch), (\.number, .number),
        (\.links, .__link), (\.phoneNumbers, .__phoneNumber), (\.emailAddresses, .__emailAddress),
        (\.postalAddresses, .__postalAddress), (\.calendarEvents, .__calendarEvent),
        (\.shipmentTrackingNumbers, .__shipmentTrackingNumber), (\.flightNumbers, .__flightNumber),
        (\.moneyAmounts, .__moneyAmount)
    ]
}

private func patternSet(
    _ keyPaths: Set<PartialKeyPath<UIPasteboard.DetectedValues>>
) -> Set<UIPasteboard.DetectionPattern> {
    Set(keyPathNames().filter { keyPaths.contains($0.0) }.map { $0.1 })
}

private func looksLikeWebAddress(_ text: String) -> Bool {
    if text.isEmpty || text.contains(where: { $0.isWhitespace }) { return false }
    let lower = text.lowercased()
    if lower.hasPrefix("http://") || lower.hasPrefix("https://") { return URL(string: text)?.host != nil }
    let host = lower.split(separator: "/", maxSplits: 1)[0]
    if host.contains("@") || host.contains(":") { return false }
    let parts = host.split(separator: ".", omittingEmptySubsequences: false)
    guard parts.count > 1, parts.allSatisfy({ !$0.isEmpty }) else { return false }
    let ending = parts[parts.count - 1]
    return ending.count >= 2 && ending.allSatisfy { $0.isLetter }
}

@objc private protocol PasteboardMatching {
    @objc(_detectedMatchesForPattern:itemIndex:)
    func matches(pattern: String, item: Int) -> [AnyObject]
}

extension UIPasteboard {
    private func found<Match>(_ pattern: UIPasteboard.DetectionPattern, item: Int) -> [Match] {
        guard responds(to: Selector(("_detectedMatchesForPattern:itemIndex:"))) else { return [] }
        let calls = unsafeBitCast(self, to: PasteboardMatching.self)
        return calls.matches(pattern: pattern.rawValue, item: item).compactMap { $0 as? Match }
    }

    /// Everything asked for that one item's text holds.
    private func values(
        for patterns: Set<UIPasteboard.DetectionPattern>, item: Int
    ) -> DetectedValues {
        var values = DetectedValues()
        let strings = self.strings ?? []
        guard item >= 0, item < strings.count else { return values }
        let text = strings[item].trimmingCharacters(in: .whitespacesAndNewlines)
        let isAddress = looksLikeWebAddress(text)
        if patterns.contains(.probableWebURL) && isAddress { values.probableWebURL = text }
        if patterns.contains(.probableWebSearch) && !isAddress && !text.isEmpty { values.probableWebSearch = text }
        if patterns.contains(.number) { values.number = Double(text) }
        if patterns.contains(.__link) { values.links = found(.__link, item: item) }
        if patterns.contains(.__phoneNumber) { values.phoneNumbers = found(.__phoneNumber, item: item) }
        if patterns.contains(.__emailAddress) { values.emailAddresses = found(.__emailAddress, item: item) }
        if patterns.contains(.__postalAddress) { values.postalAddresses = found(.__postalAddress, item: item) }
        if patterns.contains(.__calendarEvent) { values.calendarEvents = found(.__calendarEvent, item: item) }
        if patterns.contains(.__shipmentTrackingNumber) {
            values.shipmentTrackingNumbers = found(.__shipmentTrackingNumber, item: item)
        }
        if patterns.contains(.__flightNumber) { values.flightNumbers = found(.__flightNumber, item: item) }
        if patterns.contains(.__moneyAmount) { values.moneyAmounts = found(.__moneyAmount, item: item) }
        let present: [Bool] = [
            !values.probableWebURL.isEmpty, !values.probableWebSearch.isEmpty, values.number != nil,
            !values.links.isEmpty, !values.phoneNumbers.isEmpty, !values.emailAddresses.isEmpty,
            !values.postalAddresses.isEmpty, !values.calendarEvents.isEmpty,
            !values.shipmentTrackingNumbers.isEmpty, !values.flightNumbers.isEmpty, !values.moneyAmounts.isEmpty
        ]
        values.patterns = Set(zip(keyPathNames(), present).filter { $0.1 }.map { $0.0.0 })
        return values
    }

    private func items(_ itemSet: IndexSet?) -> [Int] {
        itemSet.map { $0.filter { $0 < numberOfItems } } ?? Array(0..<numberOfItems)
    }

    private func foundPatterns(_ values: DetectedValues) -> Set<UIPasteboard.DetectionPattern> {
        patternSet(values.patterns)
    }

    private func dictionary(_ values: DetectedValues) -> [UIPasteboard.DetectionPattern: Any] {
        var result: [UIPasteboard.DetectionPattern: Any] = [:]
        for (keyPath, pattern) in keyPathNames() where values.patterns.contains(keyPath) {
            switch pattern {
            case .probableWebURL: result[pattern] = values.probableWebURL
            case .probableWebSearch: result[pattern] = values.probableWebSearch
            case .number: result[pattern] = values.number
            default: result[pattern] = values[keyPath: keyPath]
            }
        }
        return result
    }

    private func answer<Value>(
        _ value: Value, to completionHandler: @escaping (Result<Value, any Error>) -> ()
    ) {
        DispatchQueue.main.async { completionHandler(.success(value)) }
    }

    public func detectPatterns(
        for patterns: Set<UIPasteboard.DetectionPattern>,
        completionHandler: @escaping (Result<Set<UIPasteboard.DetectionPattern>, any Error>) -> ()
    ) {
        answer(foundPatterns(values(for: patterns, item: 0)), to: completionHandler)
    }

    public func detectPatterns(
        for keyPaths: Set<PartialKeyPath<UIPasteboard.DetectedValues>>,
        completionHandler: @escaping (Result<Set<PartialKeyPath<UIPasteboard.DetectedValues>>, any Error>) -> ()
    ) {
        answer(values(for: patternSet(keyPaths), item: 0).patterns, to: completionHandler)
    }

    public func detectedPatterns(
        for keyPaths: Set<PartialKeyPath<UIPasteboard.DetectedValues>>
    ) async throws -> Set<PartialKeyPath<UIPasteboard.DetectedValues>> {
        values(for: patternSet(keyPaths), item: 0).patterns
    }

    public func detectPatterns(
        for patterns: Set<UIPasteboard.DetectionPattern>, inItemSet itemSet: IndexSet?,
        completionHandler: @escaping (Result<[Set<UIPasteboard.DetectionPattern>], any Error>) -> ()
    ) {
        answer(items(itemSet).map { foundPatterns(values(for: patterns, item: $0)) }, to: completionHandler)
    }

    public func detectPatterns(
        for keyPaths: Set<PartialKeyPath<UIPasteboard.DetectedValues>>, inItemSet itemSet: IndexSet?,
        completionHandler: @escaping (Result<[Set<PartialKeyPath<UIPasteboard.DetectedValues>>], any Error>) -> ()
    ) {
        answer(items(itemSet).map { values(for: patternSet(keyPaths), item: $0).patterns }, to: completionHandler)
    }

    public func detectedPatterns(
        for keyPaths: Set<PartialKeyPath<UIPasteboard.DetectedValues>>, inItemSet itemSet: IndexSet?
    ) async throws -> [Set<PartialKeyPath<UIPasteboard.DetectedValues>>] {
        items(itemSet).map { values(for: patternSet(keyPaths), item: $0).patterns }
    }

    public func detectValues(
        for patterns: Set<UIPasteboard.DetectionPattern>,
        completionHandler: @escaping (Result<[UIPasteboard.DetectionPattern: Any], any Error>) -> ()
    ) {
        answer(dictionary(values(for: patterns, item: 0)), to: completionHandler)
    }

    public func detectValues(
        for keyPaths: Set<PartialKeyPath<UIPasteboard.DetectedValues>>,
        completionHandler: @escaping (Result<UIPasteboard.DetectedValues, any Error>) -> ()
    ) {
        answer(values(for: patternSet(keyPaths), item: 0), to: completionHandler)
    }

    public func detectedValues(
        for keyPaths: Set<PartialKeyPath<UIPasteboard.DetectedValues>>
    ) async throws -> UIPasteboard.DetectedValues {
        values(for: patternSet(keyPaths), item: 0)
    }

    public func detectValues(
        for patterns: Set<UIPasteboard.DetectionPattern>, inItemSet itemSet: IndexSet?,
        completionHandler: @escaping (Result<[[UIPasteboard.DetectionPattern: Any]], any Error>) -> ()
    ) {
        answer(items(itemSet).map { dictionary(values(for: patterns, item: $0)) }, to: completionHandler)
    }

    public func detectValues(
        for keyPaths: Set<PartialKeyPath<UIPasteboard.DetectedValues>>, inItemSet itemSet: IndexSet?,
        completionHandler: @escaping (Result<[UIPasteboard.DetectedValues], any Error>) -> ()
    ) {
        answer(items(itemSet).map { values(for: patternSet(keyPaths), item: $0) }, to: completionHandler)
    }

    public func detectedValues(
        for keyPaths: Set<PartialKeyPath<UIPasteboard.DetectedValues>>, inItemSet itemSet: IndexSet?
    ) async throws -> [UIPasteboard.DetectedValues] {
        items(itemSet).map { values(for: patternSet(keyPaths), item: $0) }
    }
}
