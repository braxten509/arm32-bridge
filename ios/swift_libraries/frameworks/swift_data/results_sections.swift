// Search results put into titled sections (iOS 27).
//
// Used by apps, results_observer.swift and the queries of the SwiftUI layer.
// Uses the results collection of fetch_descriptor.swift.
//
// Main parts, in order: one section, all sections, comparing them and building them.

import Foundation

public struct ResultsSection<Element, SectionTitle>: Identifiable, RandomAccessCollection
where Element: PersistentModel, SectionTitle: Hashable {
    public let title: SectionTitle
    private let elements: [Element]

    init(title: SectionTitle, elements: [Element]) {
        self.title = title
        self.elements = elements
    }

    public init(title: SectionTitle, _ results: FetchResultsCollection<Element>) {
        self.init(title: title, elements: Array(results))
    }

    public var id: SectionTitle { title }

    public var startIndex: Int { 0 }

    public var endIndex: Int { elements.count }

    public subscript(position: Int) -> Element { elements[position] }
}

public struct SectionedResults<Element, SectionTitle>: RandomAccessCollection
where Element: PersistentModel, SectionTitle: Hashable {
    private let sections: [ResultsSection<Element, SectionTitle>]

    public init(_ sections: [ResultsSection<Element, SectionTitle>]) {
        self.sections = sections
    }

    /// Sections in the order their first element comes in.
    init(_ elements: [Element], title: (Element) -> SectionTitle?) {
        var order: [SectionTitle] = []
        var members: [SectionTitle: [Element]] = [:]
        for element in elements {
            guard let heading = title(element) else { continue }
            if members[heading] == nil { order.append(heading) }
            members[heading, default: []].append(element)
        }
        sections = order.map { ResultsSection(title: $0, elements: members[$0] ?? []) }
    }

    public var startIndex: Int { 0 }

    public var endIndex: Int { sections.count }

    public subscript(position: Int) -> ResultsSection<Element, SectionTitle> { sections[position] }

    public subscript(sectionTitle title: SectionTitle) -> ResultsSection<Element, SectionTitle>? {
        sections.first { $0.title == title }
    }

    public func contains(sectionTitle title: SectionTitle) -> Bool {
        sections.contains { $0.title == title }
    }

    public func index(ofSectionTitled title: SectionTitle) -> Int? {
        sections.firstIndex { $0.title == title }
    }

    public var sectionTitles: [SectionTitle] { sections.map(\.title) }
}

extension ResultsSection: Equatable {
    public static func == (
        lhs: ResultsSection<Element, SectionTitle>, rhs: ResultsSection<Element, SectionTitle>
    ) -> Bool {
        lhs.title == rhs.title && lhs.elements == rhs.elements
    }
}

extension SectionedResults: Equatable {
    public static func == (
        lhs: SectionedResults<Element, SectionTitle>, rhs: SectionedResults<Element, SectionTitle>
    ) -> Bool {
        lhs.sections == rhs.sections
    }
}

/// Puts found models into sections for the queries of the SwiftUI layer.
public func _computeSections<Element, Elements, Title>(
    _ elements: Elements, in context: ModelContext, resolveSection: (Element) -> Title?
) -> SectionedResults<Element, Title>
where Element: PersistentModel, Element == Elements.Element, Elements: RandomAccessCollection, Title: Hashable {
    SectionedResults(Array(elements), title: resolveSection)
}
