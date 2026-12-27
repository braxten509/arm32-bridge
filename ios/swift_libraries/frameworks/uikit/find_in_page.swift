// Lets a view be searched by the system's find panel.
//
// Used by views that offer their own text to find and replace.
// Uses the Objective-C find session, which is handed an object that passes each call to Swift.
//
// Main parts, in order: the collector of results, the protocol, its defaults, and the adapter.

import Foundation
import ObjectiveC

@objc private protocol SearchCollecting {
    var allFoundRanges: [UITextRange] { get }
    @objc(foundRange:forSearchString:inDocument:)
    func found(_ range: UITextRange, searchString: String, document: Any?)
    @objc(invalidateFoundRange:inDocument:)
    func invalidateRange(_ range: UITextRange, document: Any?)
    func invalidate()
    func finishedSearching()
}

public struct UITextSearchAggregator<DocumentIdentifier> where DocumentIdentifier: Hashable {
    private let collector: AnyObject

    init(collector: AnyObject) { self.collector = collector }

    private var calls: SearchCollecting { unsafeBitCast(collector, to: SearchCollecting.self) }

    public var allFoundRanges: [UITextRange] { calls.allFoundRanges }

    public func foundRange(_ range: UITextRange, searchString: String, document: DocumentIdentifier) {
        calls.found(range, searchString: searchString, document: document)
    }

    public func invalidateFoundRange(_ range: UITextRange, document: DocumentIdentifier) {
        calls.invalidateRange(range, document: document)
    }

    public func invalidate() { calls.invalidate() }

    public func finishedSearching() { calls.finishedSearching() }
}

public protocol UITextSearching: NSObjectProtocol {
    associatedtype DocumentIdentifier: Hashable = AnyHashable?

    var selectedTextRange: UITextRange? { get }
    func compare(_ foundRange: UITextRange, toRange: UITextRange, document: DocumentIdentifier?) -> ComparisonResult
    func performTextSearch(
        queryString: String, options: UITextSearchOptions,
        resultAggregator: UITextSearchAggregator<DocumentIdentifier>)
    func decorate(foundTextRange: UITextRange, document: DocumentIdentifier?, usingStyle: UITextSearchFoundTextStyle)
    func clearAllDecoratedFoundText()
    var supportsTextReplacement: Bool { get }
    func shouldReplace(foundTextRange: UITextRange, document: DocumentIdentifier?, withText: String) -> Bool
    func replace(foundTextRange: UITextRange, document: DocumentIdentifier?, withText: String)
    func replaceAll(queryString: String, options: UITextSearchOptions, withText: String)
    func willHighlight(foundTextRange: UITextRange, document: DocumentIdentifier?)
    func scrollRangeToVisible(_ range: UITextRange, inDocument: DocumentIdentifier?)
    var selectedTextSearchDocument: DocumentIdentifier? { get }
    func compare(document: DocumentIdentifier, toDocument: DocumentIdentifier) -> ComparisonResult
}

extension UITextSearching {
    public var supportsTextReplacement: Bool { false }

    public func shouldReplace(
        foundTextRange: UITextRange, document: DocumentIdentifier?, withText: String
    ) -> Bool {
        supportsTextReplacement
    }

    public func replace(foundTextRange: UITextRange, document: DocumentIdentifier?, withText: String) {}
    public func replaceAll(queryString: String, options: UITextSearchOptions, withText: String) {}
    public func willHighlight(foundTextRange: UITextRange, document: DocumentIdentifier?) {}
    public func scrollRangeToVisible(_ range: UITextRange, inDocument: DocumentIdentifier?) {}
    public var selectedTextSearchDocument: DocumentIdentifier? { nil }

    public func compare(document: DocumentIdentifier, toDocument: DocumentIdentifier) -> ComparisonResult {
        .orderedSame
    }
}

/// Answers the Objective-C search calls with a Swift object's own.
private final class TextSearchAdapter<Object: UITextSearching>: NSObject {
    weak var object: Object?

    init(_ object: Object) { self.object = object }

    private func named(_ document: Any?) -> Object.DocumentIdentifier? {
        document as? Object.DocumentIdentifier
    }

    @objc var selectedTextRange: UITextRange? { object?.selectedTextRange }

    @objc(compareFoundRange:toRange:inDocument:)
    func compareRanges(_ first: UITextRange, _ second: UITextRange, _ document: Any?) -> ComparisonResult {
        object?.compare(first, toRange: second, document: named(document)) ?? .orderedSame
    }

    @objc(performTextSearchWithQueryString:usingOptions:resultAggregator:)
    func search(_ query: String, _ options: UITextSearchOptions, _ collector: AnyObject) {
        object?.performTextSearch(
            queryString: query, options: options,
            resultAggregator: UITextSearchAggregator<Object.DocumentIdentifier>(collector: collector))
    }

    @objc(decorateFoundTextRange:inDocument:usingStyle:)
    func decorateRange(_ range: UITextRange, _ document: Any?, _ style: UITextSearchFoundTextStyle) {
        object?.decorate(foundTextRange: range, document: named(document), usingStyle: style)
    }

    @objc func clearAllDecoratedFoundText() { object?.clearAllDecoratedFoundText() }

    @objc var supportsTextReplacement: Bool { object?.supportsTextReplacement ?? false }

    @objc(shouldReplaceFoundTextInRange:inDocument:withText:)
    func mayReplace(_ range: UITextRange, _ document: Any?, _ text: String) -> Bool {
        object?.shouldReplace(foundTextRange: range, document: named(document), withText: text) ?? false
    }

    @objc(replaceFoundTextInRange:inDocument:withText:)
    func replaceRange(_ range: UITextRange, _ document: Any?, _ text: String) {
        object?.replace(foundTextRange: range, document: named(document), withText: text)
    }

    @objc(replaceAllOccurrencesOfQueryString:usingOptions:withText:)
    func replaceEvery(_ query: String, _ options: UITextSearchOptions, _ text: String) {
        object?.replaceAll(queryString: query, options: options, withText: text)
    }

    @objc(willHighlightFoundTextRange:inDocument:)
    func highlightSoon(_ range: UITextRange, _ document: Any?) {
        object?.willHighlight(foundTextRange: range, document: named(document))
    }

    @objc(scrollRangeToVisible:inDocument:)
    func show(_ range: UITextRange, _ document: Any?) {
        object?.scrollRangeToVisible(range, inDocument: named(document))
    }

    @objc var selectedTextSearchDocument: Any? { object?.selectedTextSearchDocument }

    @objc(compareOrderFromDocument:toDocument:)
    func compareDocuments(_ first: Any, _ second: Any) -> ComparisonResult {
        guard let object, let first = named(first), let second = named(second) else { return .orderedSame }
        return object.compare(document: first, toDocument: second)
    }
}

private var adapterKey: UInt8 = 0

private func bridged<Target>(_ object: NSObject) -> Target { unsafeBitCast(object as AnyObject, to: Target.self) }

extension UITextSearchingFindSession {
    @MainActor @preconcurrency public convenience init<SearchableObject>(searchableObject: SearchableObject)
    where SearchableObject: UITextSearching {
        let adapter = TextSearchAdapter(searchableObject)
        self.init(searchableObject: bridged(adapter) as any __UITextSearching)
        objc_setAssociatedObject(self, &adapterKey, adapter, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
    }
}
