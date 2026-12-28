// Keeps a search's results current outside SwiftUI (iOS 27).
//
// Used by apps.
// Uses the context's change notices, results_sections.swift and Observation.
//
// Main parts, in order: state, what can be read and changed, searching again, and the ways to make one.

import Foundation
import Observation

public final class ResultsObserver<Element, SectionTitle> where Element: PersistentModel, SectionTitle: Hashable {
    private let registrar = ObservationRegistrar()
    private var descriptor: FetchDescriptor<Element>
    private var current = FetchResultsCollection<Element>([])
    private var grouped: SectionedResults<Element, SectionTitle>?
    private var listener: (any NSObjectProtocol)?

    public final var fetchDescriptor: FetchDescriptor<Element> { descriptor }

    public final var filterBy: Predicate<Element>? {
        get { descriptor.predicate }
        set {
            descriptor.predicate = newValue
            search()
        }
    }

    public final var sortBy: [SortDescriptor<Element>] {
        get { descriptor.sortBy }
        set {
            descriptor.sortBy = newValue
            search()
        }
    }

    public final var results: FetchResultsCollection<Element> {
        get {
            registrar.access(self, keyPath: \ResultsObserver.results)
            return current
        }
        set {
            registrar.withMutation(of: self, keyPath: \ResultsObserver.results) { current = newValue }
        }
    }

    public final var sections: SectionedResults<Element, SectionTitle>? {
        get {
            registrar.access(self, keyPath: \ResultsObserver.sections)
            return grouped
        }
        set {
            registrar.withMutation(of: self, keyPath: \ResultsObserver.sections) { grouped = newValue }
        }
    }

    public final var sectionBy: PartialKeyPath<Element>? { grouping }

    private let grouping: PartialKeyPath<Element>?
    public final let modelContext: ModelContext

    public final func element(at indexPath: IndexPath) -> Element? {
        guard indexPath.count == 2 else { return nil }
        let section = indexPath[0], row = indexPath[1]
        if let grouped {
            guard grouped.indices.contains(section), grouped[section].indices.contains(row) else { return nil }
            return grouped[section][row]
        }
        return section == 0 && current.indices.contains(row) ? current[row] : nil
    }

    public final func indexPath(for element: Element) -> IndexPath? {
        if let grouped {
            for (section, members) in grouped.enumerated() {
                if let row = members.firstIndex(where: { $0 === element }) {
                    return IndexPath(indexes: [section, row])
                }
            }
            return nil
        }
        return current.firstIndex { $0 === element }.map { IndexPath(indexes: [0, $0]) }
    }

    private init(
        _ descriptor: FetchDescriptor<Element>, grouping: PartialKeyPath<Element>?, context: ModelContext
    ) throws {
        self.descriptor = descriptor
        self.grouping = grouping
        modelContext = context
        try fill()
        listener = NotificationCenter.default.addObserver(
            forName: .modelContextChanged, object: context, queue: nil
        ) { [weak self] _ in
            self?.search()
        }
    }

    deinit {
        if let listener { NotificationCenter.default.removeObserver(listener) }
    }

    private func search() {
        try? fill()
    }

    private func fill() throws {
        let found = try modelContext.fetch(descriptor)
        results = FetchResultsCollection(found)
        guard let grouping else { return }
        sections = SectionedResults(found) { element in
            let value = element[keyPath: grouping]
            // A section's text may be optional; those without one go together.
            if SectionTitle.self == String.self {
                return (ValueConversion.flattened(value) as? String ?? "") as? SectionTitle
            }
            return value as? SectionTitle
        }
    }
}

extension ResultsObserver where SectionTitle == Never {
    public convenience init(
        fetchDescriptor: FetchDescriptor<Element> = FetchDescriptor<Element>(), modelContext: ModelContext,
        isolation: isolated (any Actor)? = #isolation
    ) throws {
        try self.init(fetchDescriptor, grouping: nil, context: modelContext)
    }

    public convenience init(
        filterBy: Predicate<Element>? = nil, sortBy: [SortDescriptor<Element>]? = nil, modelContext: ModelContext,
        isolation: isolated (any Actor)? = #isolation
    ) throws {
        try self.init(FetchDescriptor(predicate: filterBy, sortBy: sortBy ?? []), grouping: nil, context: modelContext)
    }

    public convenience init(
        fetchDescriptor: FetchDescriptor<Element> = FetchDescriptor<Element>(), modelContainer: ModelContainer,
        isolation: isolated (any Actor)? = #isolation
    ) throws {
        try self.init(fetchDescriptor, grouping: nil, context: ModelContext(modelContainer))
    }

    public convenience init(
        filterBy: Predicate<Element>? = nil, sortBy: [SortDescriptor<Element>]? = nil, modelContainer: ModelContainer,
        isolation: isolated (any Actor)? = #isolation
    ) throws {
        try self.init(
            FetchDescriptor(predicate: filterBy, sortBy: sortBy ?? []), grouping: nil,
            context: ModelContext(modelContainer))
    }
}

extension ResultsObserver where SectionTitle == String {
    public convenience init(
        fetchDescriptor: FetchDescriptor<Element> = FetchDescriptor<Element>(), sectionBy: KeyPath<Element, String>,
        modelContext: ModelContext, isolation: isolated (any Actor)? = #isolation
    ) throws {
        try self.init(fetchDescriptor, grouping: sectionBy, context: modelContext)
    }

    public convenience init(
        filterBy: Predicate<Element>? = nil, sortBy: [SortDescriptor<Element>]? = nil,
        sectionBy: KeyPath<Element, String>, modelContext: ModelContext,
        isolation: isolated (any Actor)? = #isolation
    ) throws {
        try self.init(
            FetchDescriptor(predicate: filterBy, sortBy: sortBy ?? []), grouping: sectionBy, context: modelContext)
    }

    public convenience init(
        fetchDescriptor: FetchDescriptor<Element> = FetchDescriptor<Element>(), sectionBy: KeyPath<Element, String>,
        modelContainer: ModelContainer, isolation: isolated (any Actor)? = #isolation
    ) throws {
        try self.init(fetchDescriptor, grouping: sectionBy, context: ModelContext(modelContainer))
    }

    public convenience init(
        filterBy: Predicate<Element>? = nil, sortBy: [SortDescriptor<Element>]? = nil,
        sectionBy: KeyPath<Element, String>, modelContainer: ModelContainer,
        isolation: isolated (any Actor)? = #isolation
    ) throws {
        try self.init(
            FetchDescriptor(predicate: filterBy, sortBy: sortBy ?? []), grouping: sectionBy,
            context: ModelContext(modelContainer))
    }

    public convenience init(
        fetchDescriptor: FetchDescriptor<Element> = FetchDescriptor<Element>(), sectionBy: KeyPath<Element, String?>,
        modelContext: ModelContext, isolation: isolated (any Actor)? = #isolation
    ) throws {
        try self.init(fetchDescriptor, grouping: sectionBy, context: modelContext)
    }

    public convenience init(
        filterBy: Predicate<Element>? = nil, sortBy: [SortDescriptor<Element>]? = nil,
        sectionBy: KeyPath<Element, String?>, modelContext: ModelContext,
        isolation: isolated (any Actor)? = #isolation
    ) throws {
        try self.init(
            FetchDescriptor(predicate: filterBy, sortBy: sortBy ?? []), grouping: sectionBy, context: modelContext)
    }

    public convenience init(
        fetchDescriptor: FetchDescriptor<Element> = FetchDescriptor<Element>(), sectionBy: KeyPath<Element, String?>,
        modelContainer: ModelContainer, isolation: isolated (any Actor)? = #isolation
    ) throws {
        try self.init(fetchDescriptor, grouping: sectionBy, context: ModelContext(modelContainer))
    }

    public convenience init(
        filterBy: Predicate<Element>? = nil, sortBy: [SortDescriptor<Element>]? = nil,
        sectionBy: KeyPath<Element, String?>, modelContainer: ModelContainer,
        isolation: isolated (any Actor)? = #isolation
    ) throws {
        try self.init(
            FetchDescriptor(predicate: filterBy, sortBy: sortBy ?? []), grouping: sectionBy,
            context: ModelContext(modelContainer))
    }
}

extension ResultsObserver: CustomDebugStringConvertible {
    public final var debugDescription: String {
        "ResultsObserver<\(Element.self)>(results: \(current.count), sections: \(grouped?.count ?? 0))"
    }
}

extension ResultsObserver: nonisolated Observable {}
