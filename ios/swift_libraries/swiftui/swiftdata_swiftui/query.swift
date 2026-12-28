// `@Query`: models that a view shows, which makes the view again when a change gives other results.
//
// Used by programs' views. Uses the view's model context, `State` to keep the found models and
// Observation, so that the view is made again after a change.
//
// Main parts, in order: what is kept between two makings of a view, then the wrapper itself.

import Foundation
import SwiftData
import SwiftUI

/// What a query keeps between two makings of its view.
final class QueryResults<Element: PersistentModel> {
    private let registrar = ObservationRegistrar()
    private var changes = 0
    private var listeners: [any NSObjectProtocol] = []
    private var context: ModelContext?
    private var descriptor: FetchDescriptor<Element>?
    private var isOld = true
    private var isLookingLater = false
    private(set) var found: [Element] = []
    private(set) var error: (any Error)?
    /// How the change of the view is shown, when the query asked for an animation.
    var transaction: Transaction?

    var revision: Int {
        registrar.access(self, keyPath: \QueryResults.revision)
        return changes
    }

    deinit { listeners.forEach { NotificationCenter.default.removeObserver($0) } }

    var modelContext: ModelContext? { context }

    /// Runs before a view's body: searches again if the data, the context or the question changed.
    func update(_ asked: FetchDescriptor<Element>, in given: ModelContext) {
        if context !== given {
            listen(to: given)
            isOld = true
        }
        if !isOld && descriptor == asked && asked.predicate == nil { return }
        descriptor = asked
        isOld = false
        do {
            found = try given.fetch(asked)
            error = nil
        } catch {
            found = []
            self.error = error
        }
    }

    private func listen(to given: ModelContext) {
        listeners.forEach { NotificationCenter.default.removeObserver($0) }
        context = given
        listeners = [ModelContext.didSave, Notification.Name("gamebridge.SwiftData.contextChanged")].map { name in
            NotificationCenter.default.addObserver(forName: name, object: given, queue: nil) { [weak self] _ in
                self?.becomeOld()
            }
        }
    }

    /// Looks at once, so that an animation around the change reaches the view, and once more later if the
    /// change was not all made yet. A change that leaves the results as they are does not make the view again.
    private func becomeOld() {
        // Several changes before the view is made again count as one.
        guard !isOld, !isLookingLater else { return }
        if givesOthers() { return tellView() }
        isLookingLater = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.isLookingLater = false
            if !self.isOld && self.givesOthers() { self.tellView() }
        }
    }

    private func givesOthers() -> Bool {
        guard error == nil, let context, let descriptor, let now = try? context.fetch(descriptor) else { return true }
        return !now.elementsEqual(found, by: { $0 === $1 })
    }

    private func tellView() {
        isOld = true
        let tell = { self.registrar.withMutation(of: self, keyPath: \QueryResults.revision) { self.changes += 1 } }
        if let transaction { withTransaction(transaction, tell) } else { tell() }
    }
}

extension QueryResults: Observable {}

@preconcurrency @MainActor @propertyWrapper
public struct Query<Element, Result>: @preconcurrency DynamicProperty where Element: PersistentModel {
    @Environment(\.modelContext) private var given
    @State private var kept = QueryResults<Element>()
    let descriptor: FetchDescriptor<Element>
    let transaction: Transaction?
    let shape: ([Element], ModelContext) -> Result
    let grouping: (([Element], ModelContext) -> SectionedResults<Element, String>)?

    init(
        _ descriptor: FetchDescriptor<Element>, transaction: Transaction?,
        grouping: (([Element], ModelContext) -> SectionedResults<Element, String>)? = nil,
        shape: @escaping ([Element], ModelContext) -> Result
    ) {
        self.descriptor = descriptor
        self.transaction = transaction
        self.grouping = grouping
        self.shape = shape
    }

    public var modelContext: ModelContext { given }

    public var fetchError: (any Error)? { kept.error }

    public var wrappedValue: Result {
        // Reading the revision is what has the view made again after a change.
        _ = kept.revision
        return shape(kept.found, kept.modelContext ?? given)
    }

    /// Empty for a query that was not told what to put into sections.
    public var sections: SectionedResults<Element, String> {
        _ = kept.revision
        return grouping?(kept.found, kept.modelContext ?? given) ?? SectionedResults([])
    }

    nonisolated public func update() {
        MainActor.assumeIsolated {
            kept.transaction = transaction
            kept.update(descriptor, in: given)
        }
    }
}

extension Query: @unchecked Sendable {}
