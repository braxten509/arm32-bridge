// News a context gets from elsewhere: others saved, or the stores were emptied.
//
// Used by container_core.swift, which sends it, and the context's calls, which take it up.
// Uses the main queue and a model actor's queue.
//
// Main parts, in order: what waits to be taken up, hearing, and catching up.

import Foundation
import CoreData

/// Kept until the context can take it up: on the main thread, on its actor's queue, or at its next use.
final class ContextNews {
    let lock = NSLock()
    var saved = false
    var changed: Set<PersistentIdentifier> = []
    var emptied = false
}

extension ModelContext {
    /// Marks a model actor's queue with its context, to tell whether work already runs there.
    static let queueKey = DispatchSpecificKey<ObjectIdentifier>()

    /// Core Data merges the save itself; the models' watchers still have to hear of it.
    func hear(changed: [PersistentIdentifier]) {
        news.lock.lock()
        news.saved = true
        news.changed.formUnion(changed)
        news.lock.unlock()
        catchUpSoon()
    }

    func hearEmptied() {
        news.lock.lock()
        news.emptied = true
        news.lock.unlock()
        catchUpSoon()
    }

    private func catchUpSoon() {
        if isMain {
            if Thread.isMainThread { return catchUp() }
            DispatchQueue.main.async { self.catchUp() }
        } else if let saveQueue {
            if DispatchQueue.getSpecific(key: Self.queueKey) == ObjectIdentifier(self) { return catchUp() }
            saveQueue.async { self.catchUp() }
        }
        // A context on a queue nobody knows takes the news up at its next use, on the thread that uses it.
    }

    func catchUp() {
        if isMain && !Thread.isMainThread { return }
        news.lock.lock()
        let saved = news.saved
        let changed = news.changed
        let emptied = news.emptied
        news.saved = false
        news.changed = []
        news.emptied = false
        news.lock.unlock()
        if emptied { return forgetEverything() }
        guard saved else { return }
        for identifier in changed {
            guard let storage = aliases[identifier]?.storage else { continue }
            storage.unrefreshed = [:]
            storage.announceAll()
        }
        NotificationCenter.default.post(name: .modelContextChanged, object: self)
    }
}
