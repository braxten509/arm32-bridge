// Counts the saves that touch the models and authors an app watches (iOS 27).
//
// Used by apps.
// Uses the contexts' save notices, the store's history and Observation.
//
// Main parts, in order: what is watched, the counter, what was saved since the tokens and listening.

import Foundation
import Observation

public final class HistoryObserver {
    private let registrar = ObservationRegistrar()
    private var counter = 0
    private var listener: (any NSObjectProtocol)?

    public final var eventCounter: Int {
        registrar.access(self, keyPath: \HistoryObserver.eventCounter)
        return counter
    }

    public final let modelContainer: ModelContainer
    public final let observedModels: [any PersistentModel.Type]
    public final let authors: Set<String>

    public convenience init(
        historyTokens: [String: any HistoryToken]? = nil, observedModels: [any PersistentModel.Type] = [],
        authors: Set<String> = [], modelContainer: ModelContainer,
        isolation: isolated (any Actor)? = #isolation
    ) throws {
        self.init(observedModels, authors, modelContainer)
        if let historyTokens { counter = try saves(after: Array(historyTokens.values)) }
    }

    private init(_ observed: [any PersistentModel.Type], _ authors: Set<String>, _ container: ModelContainer) {
        observedModels = observed
        self.authors = authors
        modelContainer = container
        let names = Set(observed.map { ModelShape.of($0).name })
        listener = NotificationCenter.default.addObserver(
            forName: ModelContext.didSave, object: nil, queue: nil
        ) { [weak self] note in
            self?.saved(note, names: names)
        }
    }

    deinit {
        if let listener { NotificationCenter.default.removeObserver(listener) }
    }

    /// How many saves the history holds that came after these tokens and would have been counted.
    private func saves(after tokens: [any HistoryToken]) throws -> Int {
        let given = tokens.compactMap { $0 as? DefaultHistoryToken }
        if given.isEmpty { return 0 }
        let names = Set(observedModels.map { ModelShape.of($0).name })
        let context = ModelContext(modelContainer)
        return try context.fetchHistory(HistoryDescriptor<DefaultHistoryTransaction>()).filter { transaction in
            let store = transaction.storeIdentifier
            guard let token = given.first(where: { $0.tokenValue?[store] != nil }),
                  transaction.token.isLater(than: token),
                  authors.isEmpty || authors.contains(transaction.author ?? "")
            else { return false }
            return names.isEmpty
                || transaction.changes.contains { names.contains($0.changedPersistentIdentifier.entityName) }
        }.count
    }

    private func saved(_ note: Notification, names: Set<String>) {
        guard let context = note.object as? ModelContext, context.container === modelContainer else { return }
        if !authors.isEmpty && !authors.contains(context.author ?? "") { return }
        let keys: [ModelContext.NotificationKey] = [.insertedIdentifiers, .updatedIdentifiers, .deletedIdentifiers]
        let touched = keys.flatMap { note.userInfo?[$0.rawValue] as? [PersistentIdentifier] ?? [] }
        if touched.isEmpty || !(names.isEmpty || touched.contains { names.contains($0.entityName) }) { return }
        registrar.withMutation(of: self, keyPath: \HistoryObserver.eventCounter) { counter += 1 }
    }
}

extension HistoryObserver: @unchecked Sendable {}

extension HistoryObserver: nonisolated Observable {}
