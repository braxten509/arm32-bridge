// Shows the results of a live Core Data request.
//
// Used by views with FetchRequest or SectionedFetchRequest.
// Uses the context's change notices and the view's property locations.
//
// Main parts, in order: the context setting, request storage, and fetched results.

import CoreData
import Foundation

private struct ManagedContextKey: EnvironmentKey {
    static var defaultValue: NSManagedObjectContext { return emptyContext }
    private static let emptyContext = NSManagedObjectContext(concurrencyType: .mainQueueConcurrencyType)
}

extension EnvironmentValues {
    public var managedObjectContext: NSManagedObjectContext {
        get { return self[ManagedContextKey.self] }
        set { self[ManagedContextKey.self] = newValue }
    }
}

@MainActor
final class FetchValues<Result: NSFetchRequestResult> {
    let request: NSFetchRequest<Result>
    let transaction: Transaction
    private weak var context: NSManagedObjectContext?
    private var observer: NSObjectProtocol?
    private let revision = KeptValue(0)
    private var results: [Result] = []

    init(_ request: NSFetchRequest<Result>, _ transaction: Transaction) {
        self.request = (request.copy() as? NSFetchRequest<Result>) ?? request
        self.transaction = transaction
    }

    deinit {
        if let observer { NotificationCenter.default.removeObserver(observer) }
    }

    func connect(_ node: Node) {
        let context = node.environment.managedObjectContext
        node.settingsRead.append { $0.managedObjectContext === context }
        if self.context !== context {
            if let observer { NotificationCenter.default.removeObserver(observer) }
            self.context = context
            observer = NotificationCenter.default.addObserver(
                forName: .NSManagedObjectContextObjectsDidChange, object: context, queue: .main
            ) { [weak self] _ in onMain { self?.refresh() } }
            refresh()
        }
    }

    func watch() { _ = revision.read() }

    var all: [Result] {
        watch()
        return results
    }

    var predicate: NSPredicate? {
        get { return request.predicate }
        set {
            request.predicate = newValue
            refresh()
        }
    }

    var descriptors: [NSSortDescriptor] {
        get { return request.sortDescriptors ?? [] }
        set {
            request.sortDescriptors = newValue
            refresh()
        }
    }

    private func refresh() {
        guard let context else { return }
        results = (try? context.fetch(request)) ?? []
        revision.write(revision.quietly + 1, .now.merging(transaction))
    }
}

func fetchDescription<Result: NSFetchRequestResult>(
    _ type: Result.Type, _ entity: NSEntityDescription?, _ descriptors: [NSSortDescriptor], _ predicate: NSPredicate?
) -> NSFetchRequest<Result> {
    let request = NSFetchRequest<Result>()
    if let entity {
        request.entity = entity
    } else if let model = type as? NSManagedObject.Type {
        request.entity = model.entity()
    }
    request.sortDescriptors = descriptors
    request.predicate = predicate
    return request
}

@MainActor @preconcurrency @propertyWrapper
public struct FetchRequest<Result: NSFetchRequestResult>: DynamicProperty, @preconcurrency ConnectedProperty {
    @MainActor @preconcurrency
    public struct Configuration {
        public var nsPredicate: NSPredicate?
        public var nsSortDescriptors: [NSSortDescriptor]
    }

    private var values: FetchValues<Result>

    public init(fetchRequest: NSFetchRequest<Result>, transaction: Transaction) {
        values = FetchValues(fetchRequest, transaction)
    }

    public init(fetchRequest: NSFetchRequest<Result>, animation: Animation? = nil) {
        self.init(fetchRequest: fetchRequest, transaction: Transaction(animation: animation))
    }

    public init(
        entity: NSEntityDescription, sortDescriptors: [NSSortDescriptor],
        predicate: NSPredicate? = nil, animation: Animation? = nil
    ) {
        self.init(fetchRequest: fetchDescription(Result.self, entity, sortDescriptors, predicate), animation: animation)
    }

    public init(
        sortDescriptors: [NSSortDescriptor], predicate: NSPredicate? = nil, animation: Animation? = nil
    ) {
        self.init(fetchRequest: fetchDescription(Result.self, nil, sortDescriptors, predicate), animation: animation)
    }

    public var wrappedValue: FetchedResults<Result> { return FetchedResults(values: values) }

    public var projectedValue: Binding<Configuration> {
        let values = values
        return Binding(
            get: {
                return Configuration(nsPredicate: values.predicate, nsSortDescriptors: values.descriptors)
            },
            set: { configuration in
                values.predicate = configuration.nsPredicate
                values.descriptors = configuration.nsSortDescriptors
            })
    }

    public mutating func update() {
        if let node = Node.current { values.connect(node) }
    }

    mutating func connect(_ node: Node, _ place: Int) {
        if let kept = node.kept[place] as? FetchValues<Result> {
            values = kept
        } else {
            node.kept[place] = values
        }
        values.connect(node)
    }
}

@MainActor @preconcurrency
public struct FetchedResults<Result: NSFetchRequestResult>: @preconcurrency RandomAccessCollection {
    let values: FetchValues<Result>

    nonisolated public var startIndex: Int { return 0 }
    public var endIndex: Int { return values.all.count }
    public subscript(position: Int) -> Result { return values.all[position] }

    public var nsPredicate: NSPredicate? {
        get { return values.predicate }
        nonmutating set { values.predicate = newValue }
    }

    public var nsSortDescriptors: [NSSortDescriptor] {
        get { return values.descriptors }
        nonmutating set { values.descriptors = newValue }
    }
}
