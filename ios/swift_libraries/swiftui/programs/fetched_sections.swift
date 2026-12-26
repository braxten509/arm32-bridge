// Groups live Core Data results by their section keys.
//
// Used by views that show saved objects in sections.
// Uses the shared fetch storage and ordinary collections.
//
// Main parts, in order: section storage, the request, and its results.

import CoreData
import Foundation

@MainActor
final class FetchSections<Identifier: Hashable, Result: NSFetchRequestResult> {
    let values: FetchValues<Result>
    private let identifier: KeptValue<KeyPath<Result, Identifier>>

    init(_ values: FetchValues<Result>, _ path: KeyPath<Result, Identifier>) {
        self.values = values
        identifier = KeptValue(path)
    }

    var path: KeyPath<Result, Identifier> {
        get { return identifier.read() }
        set { identifier.write(newValue, .now) }
    }

    var sections: [SectionedFetchResults<Identifier, Result>.Section] {
        let path = path
        var grouped: [(Identifier, [Result])] = []
        var positions: [Identifier: Int] = [:]
        for result in values.all {
            let key = result[keyPath: path]
            if let position = positions[key] {
                grouped[position].1.append(result)
            } else {
                positions[key] = grouped.count
                grouped.append((key, [result]))
            }
        }
        return grouped.map { return .init(id: $0.0, rows: $0.1) }
    }
}

@MainActor @preconcurrency @propertyWrapper
public struct SectionedFetchRequest<SectionIdentifier: Hashable, Result: NSFetchRequestResult>:
    DynamicProperty, @preconcurrency ConnectedProperty
{
    public struct Configuration {
        public var nsPredicate: NSPredicate?
        public var nsSortDescriptors: [NSSortDescriptor]
        public var sectionIdentifier: KeyPath<Result, SectionIdentifier>
    }

    private var storage: FetchSections<SectionIdentifier, Result>

    public init(
        fetchRequest: NSFetchRequest<Result>, sectionIdentifier: KeyPath<Result, SectionIdentifier>,
        transaction: Transaction
    ) {
        storage = FetchSections(FetchValues(fetchRequest, transaction), sectionIdentifier)
    }

    public init(
        fetchRequest: NSFetchRequest<Result>, sectionIdentifier: KeyPath<Result, SectionIdentifier>,
        animation: Animation? = nil
    ) {
        self.init(
            fetchRequest: fetchRequest, sectionIdentifier: sectionIdentifier,
            transaction: Transaction(animation: animation))
    }

    public init(
        entity: NSEntityDescription, sectionIdentifier: KeyPath<Result, SectionIdentifier>,
        sortDescriptors: [NSSortDescriptor], predicate: NSPredicate? = nil, animation: Animation? = nil
    ) {
        self.init(
            fetchRequest: fetchDescription(Result.self, entity, sortDescriptors, predicate),
            sectionIdentifier: sectionIdentifier, animation: animation)
    }

    public init(
        sectionIdentifier: KeyPath<Result, SectionIdentifier>,
        sortDescriptors: [NSSortDescriptor], predicate: NSPredicate? = nil, animation: Animation? = nil
    ) {
        self.init(
            fetchRequest: fetchDescription(Result.self, nil, sortDescriptors, predicate),
            sectionIdentifier: sectionIdentifier, animation: animation)
    }

    public var wrappedValue: SectionedFetchResults<SectionIdentifier, Result> {
        return SectionedFetchResults(storage: storage)
    }

    public var projectedValue: Binding<Configuration> {
        let storage = storage
        return Binding(
            get: {
                Configuration(
                    nsPredicate: storage.values.predicate, nsSortDescriptors: storage.values.descriptors,
                    sectionIdentifier: storage.path)
            },
            set: { configuration in
                storage.values.predicate = configuration.nsPredicate
                storage.values.descriptors = configuration.nsSortDescriptors
                storage.path = configuration.sectionIdentifier
            })
    }

    public func update() {
        if let node = Node.current { storage.values.connect(node) }
    }

    mutating func connect(_ node: Node, _ place: Int) {
        if let kept = node.kept[place] as? FetchSections<SectionIdentifier, Result> {
            storage = kept
        } else {
            node.kept[place] = storage
        }
        storage.values.connect(node)
    }
}

@MainActor @preconcurrency
public struct SectionedFetchResults<SectionIdentifier: Hashable, Result: NSFetchRequestResult>:
    RandomAccessCollection
{
    @MainActor @preconcurrency
    public struct Section: RandomAccessCollection, @preconcurrency Identifiable {
        public let id: SectionIdentifier
        nonisolated(unsafe) let rows: [Result]
        nonisolated public var startIndex: Int { return rows.startIndex }
        nonisolated public var endIndex: Int { return rows.endIndex }
        nonisolated public subscript(position: Int) -> Result { return rows[position] }
    }

    let storage: FetchSections<SectionIdentifier, Result>

    nonisolated public var startIndex: Int { return 0 }
    nonisolated public var endIndex: Int { return onMain { storage.sections.count } }
    nonisolated public subscript(position: Int) -> Section { return onMain { storage.sections[position] } }

    public var nsPredicate: NSPredicate? {
        get { return storage.values.predicate }
        nonmutating set { storage.values.predicate = newValue }
    }

    public var nsSortDescriptors: [NSSortDescriptor] {
        get { return storage.values.descriptors }
        nonmutating set { storage.values.descriptors = newValue }
    }

    public var sectionIdentifier: KeyPath<Result, SectionIdentifier> {
        get { return storage.path }
        nonmutating set { storage.path = newValue }
    }
}
