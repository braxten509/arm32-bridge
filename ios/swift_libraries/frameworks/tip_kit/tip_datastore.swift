// What is remembered about tips, events and parameters, and the deciding of each tip's status.
//
// Used by every other part of TipKit.
// Uses a JSON file in the app's Application Support folder.
//
// Main parts, in order: what is kept, the store's state, status, changes, watching, then saving.

import Combine
import Foundation

struct KeptDonation: Codable {
    var date: Date
    var info: Data
}

private struct KeptTip: Codable {
    var reason: Int?
    var displayCount = 0
    var displayDuration: TimeInterval = 0
}

private struct KeptRecords: Codable {
    var tips: [String: KeptTip] = [:]
    var events: [String: [KeptDonation]] = [:]
    var parameters: [String: Data] = [:]
    var lastShown: Date?
}

struct TestingSwitches {
    var showAll = false
    var hideAll = false
    var shown: Set<ObjectIdentifier> = []
    var hidden: Set<ObjectIdentifier> = []
}

private let reasons: [Tips.InvalidationReason] = [
    .actionPerformed, .displayCountExceeded, .displayDurationExceeded, .tipClosed,
]

final class TipStore: ObservableObject, @unchecked Sendable {
    static let shared = TipStore()

    private let lock = NSLock()
    private let writing = DispatchQueue(label: "tips.datastore")
    private var configured = false
    /// False only when an unreadable file could not be moved out of the way.
    private var writable = true
    private var folder: URL?
    private var frequency: TimeInterval = 0
    private var records = KeptRecords()
    private var transient: [String: Data] = [:]
    /// Tips on the screen now, and since when.
    private var showing: [String: Date] = [:]
    private var asked = TestingSwitches()
    private var testing = TestingSwitches()
    private var watchers: [UUID: () -> Void] = [:]

    private var file: URL {
        let base = folder
            ?? FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent(".tipkit")
        return base.appendingPathComponent("tips.json")
    }

    func configure(folder: URL?, frequency: ConfigurationFrequency) {
        lock.withLock {
            if configured { return }
            configured = true
            self.folder = folder
            let parts = frequency.duration.components
            self.frequency = TimeInterval(parts.seconds)
            testing = asked
            if var kept = readSaved() {
                // What the app set before configuring is newer than the file.
                kept.parameters.merge(records.parameters) { _, newer in newer }
                for (name, donations) in records.events {
                    kept.events[name, default: []] += donations
                }
                records = kept
            }
        }
        changed()
    }

    /// The saved records. A file that cannot be read is kept aside, so that nothing writes over it.
    private func readSaved() -> KeptRecords? {
        guard FileManager.default.fileExists(atPath: file.path) else { return nil }
        if let data = try? Data(contentsOf: file),
            let kept = try? JSONDecoder().decode(KeptRecords.self, from: data) {
            return kept
        }
        let aside = file.deletingLastPathComponent()
            .appendingPathComponent("tips-unreadable-" + UUID().uuidString + ".json")
        writable = (try? FileManager.default.moveItem(at: file, to: aside)) != nil
        return nil
    }

    func reset() throws {
        try lock.withLock {
            if configured { throw TipKitError.tipsDatastoreAlreadyConfigured }
            records = KeptRecords()
            try? FileManager.default.removeItem(at: file)
        }
    }

    func test(_ change: (inout TestingSwitches) -> Void) {
        lock.withLock { change(&asked) }
    }

    /// How a tip stands now. The tip's own rules run outside the lock.
    func status(of tip: any Tip) -> Tips.Status {
        let type = kind(of: tip)
        let name = tip.id
        let (isConfigured, switches, kept, onScreen) = lock.withLock {
            (configured, testing, records.tips[name] ?? KeptTip(), showing[name] != nil)
        }
        guard isConfigured else { return .pending }
        if switches.hidden.contains(type) { return .pending }
        if switches.shown.contains(type) || switches.showAll { return .available }
        if switches.hideAll { return .pending }
        if let reason = kept.reason, reasons.indices.contains(reason) {
            return .invalidated(reasons[reason])
        }
        var ignoresFrequency = false
        for option in tip.options {
            if let limit = option as? Tips.MaxDisplayCount, !onScreen, kept.displayCount >= limit.value {
                return .invalidated(.displayCountExceeded)
            }
            if let limit = option as? Tips.MaxDisplayDuration, kept.displayDuration >= limit.value {
                return .invalidated(.displayDurationExceeded)
            }
            if let ignores = option as? Tips.IgnoresDisplayFrequency {
                ignoresFrequency = ignores.value
            }
        }
        if !tip.rules.allSatisfy({ $0.holds() }) { return .pending }
        if !ignoresFrequency && kept.displayCount == 0 {
            let tooSoon = lock.withLock {
                guard let last = records.lastShown else { return false }
                return Date().timeIntervalSince(last) < frequency
            }
            if tooSoon { return .pending }
        }
        return .available
    }

    func invalidate(_ name: String, _ reason: Tips.InvalidationReason) {
        lock.withLock {
            var tip = records.tips[name] ?? KeptTip()
            if tip.reason == nil {
                tip.reason = reasons.firstIndex(of: reason)
            }
            records.tips[name] = tip
        }
        changed()
    }

    func resetEligibility(_ name: String) {
        lock.withLock { records.tips[name] = nil }
        changed()
    }

    func appeared(_ name: String) {
        let isNew = lock.withLock {
            if showing[name] != nil { return false }
            showing[name] = Date()
            var tip = records.tips[name] ?? KeptTip()
            tip.displayCount += 1
            records.tips[name] = tip
            records.lastShown = Date()
            return true
        }
        if isNew { save() }
    }

    func disappeared(_ name: String) {
        let wasShowing = lock.withLock {
            guard let since = showing.removeValue(forKey: name) else { return false }
            var tip = records.tips[name] ?? KeptTip()
            tip.displayDuration += Date().timeIntervalSince(since)
            records.tips[name] = tip
            return true
        }
        if wasShowing { changed() }
    }

    func donations(of name: String) -> [KeptDonation] {
        lock.withLock { records.events[name] ?? [] }
    }

    func donate(name: String, info: Data, limit: Tips.DonationLimit?) {
        lock.withLock {
            var donations = records.events[name] ?? []
            donations.append(KeptDonation(date: Date(), info: info))
            if let age = limit?.maximumAge {
                let earliest = Date().addingTimeInterval(-Double(age.seconds))
                donations.removeAll { $0.date < earliest }
            }
            let most = limit?.maximumCount ?? 1000
            if donations.count > most {
                donations.removeFirst(donations.count - max(0, most))
            }
            records.events[name] = donations
        }
        changed()
    }

    func deleteDonations(of name: String) {
        lock.withLock { records.events[name] = nil }
        changed()
    }

    func parameter(_ name: String) -> Data? {
        lock.withLock { transient[name] ?? records.parameters[name] }
    }

    func setParameter(_ name: String, _ value: Data, transient isTransient: Bool) {
        lock.withLock {
            if isTransient {
                transient[name] = value
            } else {
                records.parameters[name] = value
            }
        }
        changed()
    }

    func watch(_ action: @escaping () -> Void) -> UUID {
        let key = UUID()
        lock.withLock { watchers[key] = action }
        return key
    }

    func unwatch(_ key: UUID) {
        lock.withLock { watchers[key] = nil }
    }

    func updates(of tip: any Tip) -> AsyncStream<Tips.Status> {
        AsyncStream { continuation in
            let last = LastStatus()
            continuation.yield(.pending)
            let tell: @Sendable () -> Void = {
                let status = self.status(of: tip)
                if last.change(to: status) {
                    continuation.yield(status)
                }
            }
            let key = watch(tell)
            continuation.onTermination = { _ in self.unwatch(key) }
            DispatchQueue.main.async(execute: tell)
        }
    }

    /// Saves and tells views and watchers, on the main thread.
    // Kept out of its callers: the compiler fails on the block below when it lands in an async function.
    @inline(never)
    private func changed() {
        save()
        DispatchQueue.main.async {
            self.objectWillChange.send()
            let actions = self.lock.withLock { Array(self.watchers.values) }
            for action in actions {
                action()
            }
        }
    }

    private func save() {
        writing.async {
            // Copied here, on the one writing queue: an older copy can then never be written last.
            let (mayWrite, copy, target) = self.lock.withLock {
                (self.configured && self.writable, self.records, self.file)
            }
            guard mayWrite else { return }
            try? FileManager.default.createDirectory(
                at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
            if let data = try? JSONEncoder().encode(copy) {
                try? data.write(to: target, options: .atomic)
            }
        }
    }
}

typealias ConfigurationFrequency = Tips.ConfigurationOption.DisplayFrequency

private final class LastStatus: @unchecked Sendable {
    private let lock = NSLock()
    private var status = Tips.Status.pending

    func change(to new: Tips.Status) -> Bool {
        lock.withLock {
            if status == new { return false }
            status = new
            return true
        }
    }
}

extension NSLock {
    /// Runs the body with the lock held. Apple's Foundation copies this into programs; ours has no such call.
    func withLock<Result>(_ body: () throws -> Result) rethrows -> Result {
        lock()
        defer { unlock() }
        return try body()
    }
}
