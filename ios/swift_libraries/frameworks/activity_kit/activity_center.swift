// What all live activities of the app share: the one switch, the running ones, their saving and their listeners.
//
// Used by `activity.swift`, and by whoever shows activities outside the app (through the C calls at the end).
// Uses a plist file in the app's Library folder, so that activities outlive a new start of the app.
//
// Main parts, in order: feeds for async sequences, the saved form, the center, authorization, and the C calls.
//
// The C calls, for the side that shows activities:
// `gamebridge_activities_set_allowed(Bool)` is the one switch, on at first, as an iPhone with Live Activities allowed.
// `gamebridge_activities_listen(listener)` tells each change as (type name, id, state number, attributes JSON,
// content JSON); the state number counts pending, active, ended, dismissed, stale from 0.

import Foundation

/// Hands every element sent to all who listen at that moment.
final class Feed<Element>: @unchecked Sendable {
    private let lock = NSLock()
    private var listeners: [Int: AsyncStream<Element>.Continuation] = [:]
    private var lastListener = 0
    private var finished = false

    func listen(starting first: [Element] = []) -> FeedReader<Element> {
        let stream = AsyncStream<Element> { continuation in
            lock.lock()
            defer { lock.unlock() }
            for element in first { _ = continuation.yield(element) }
            // A feed that has ended gives its last state and ends.
            if finished {
                continuation.finish()
                return
            }
            lastListener += 1
            let number = lastListener
            listeners[number] = continuation
            continuation.onTermination = { [weak self] _ in self?.forget(number) }
        }
        return FeedReader(stream.makeAsyncIterator())
    }

    func send(_ element: Element) {
        lock.lock()
        let current = Array(listeners.values)
        lock.unlock()
        for listener in current { _ = listener.yield(element) }
    }

    func finish() {
        lock.lock()
        let current = Array(listeners.values)
        listeners = [:]
        finished = true
        lock.unlock()
        for listener in current { listener.finish() }
    }

    private func forget(_ number: Int) {
        lock.lock()
        listeners[number] = nil
        lock.unlock()
    }
}

/// One listener's place in a feed.
final class FeedReader<Element>: @unchecked Sendable {
    private var iterator: AsyncStream<Element>.Iterator

    init(_ iterator: AsyncStream<Element>.Iterator) { self.iterator = iterator }

    func next() async -> Element? { await iterator.next() }
}

/// An activity as it is kept in the file.
struct SavedActivity: Codable {
    var id: String
    var attributes: Data
    var state: Data
    var staleDate: Date?
    var relevanceScore: Double
    var started: Date
    var ended: Date?
    var dismissal: Date?
    /// When a scheduled one starts, and the time of the last change that was taken.
    var start: Date?
    var changedAt: Date?
}

/// How long an activity runs before the system ends it.
let activityLifetime: TimeInterval = 8 * 60 * 60
/// How long an ended activity stays on the lock screen at most.
let activityLingering: TimeInterval = 4 * 60 * 60
/// The most that attributes and content may take together.
let activitySizeLimit = 4096

typealias ActivityListener = @convention(c) (
    UnsafePointer<CChar>, UnsafePointer<CChar>, Int32, UnsafePointer<CChar>, UnsafePointer<CChar>
) -> Void

final class ActivityCenter: @unchecked Sendable {
    static let shared = ActivityCenter()

    /// Guards everything below; taken again by the same thread while types load their saved activities.
    let lock = NSRecursiveLock()
    var allowed = true
    var listener: ActivityListener?
    var registries: [ObjectIdentifier: AnyObject] = [:]
    let enablement = Feed<Bool>()

    /// Whether the app says in its Info.plist that it has Live Activities.
    var isDeclared: Bool {
        (Bundle.main.object(forInfoDictionaryKey: "NSSupportsLiveActivities") as? Bool) ?? false
    }

    /// Apple's answers "enabled" even to a program that doesn't declare activities; only its request fails.
    var isEnabled: Bool {
        lock.lock()
        defer { lock.unlock() }
        return allowed
    }

    private var file: URL? {
        FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask).first?
            .appendingPathComponent("gamebridge_live_activities.plist")
    }

    private func readAll() -> [String: [SavedActivity]] {
        guard let file, let data = try? Data(contentsOf: file) else { return [:] }
        return (try? PropertyListDecoder().decode([String: [SavedActivity]].self, from: data)) ?? [:]
    }

    func saved(of type: String) -> [SavedActivity] {
        lock.lock()
        defer { lock.unlock() }
        return readAll()[type] ?? []
    }

    func save(_ activities: [SavedActivity], of type: String) {
        lock.lock()
        defer { lock.unlock() }
        var all = readAll()
        all[type] = activities.isEmpty ? nil : activities
        guard let file, let data = try? PropertyListEncoder().encode(all) else { return }
        let folder = file.deletingLastPathComponent()
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? data.write(to: file, options: .atomic)
    }

    func tell(type: String, id: String, state: ActivityState, attributes: Data, content: Data) {
        lock.lock()
        let current = listener
        lock.unlock()
        guard let current else { return }
        let number: Int32 =
            switch state {
            case .pending: 0
            case .active: 1
            case .ended: 2
            case .dismissed: 3
            case .stale: 4
            }
        type.withCString { type in
            id.withCString { id in
                String(decoding: attributes, as: UTF8.self).withCString { attributes in
                    String(decoding: content, as: UTF8.self).withCString { content in
                        current(type, id, number, attributes, content)
                    }
                }
            }
        }
    }

    func setAllowed(_ value: Bool) {
        lock.lock()
        let changed = allowed != value
        allowed = value
        lock.unlock()
        if changed { enablement.send(value) }
    }
}

final public class ActivityAuthorizationInfo {
    public struct ActivityEnablementUpdates: AsyncSequence {
        public typealias Element = Bool

        public func makeAsyncIterator() -> Iterator {
            Iterator(reader: ActivityCenter.shared.enablement.listen(starting: [ActivityCenter.shared.isEnabled]))
        }

        public struct Iterator: AsyncIteratorProtocol {
            let reader: FeedReader<Bool>

            public mutating func next() async -> Bool? { await reader.next() }
        }
    }

    public struct FrequentPushEnablementUpdates: AsyncSequence {
        public typealias Element = Bool

        public func makeAsyncIterator() -> Iterator {
            // Pushes never come here, so the answer is one "off" and nothing after it.
            let feed = Feed<Bool>()
            let reader = feed.listen(starting: [false])
            return Iterator(reader: reader, feed: feed)
        }

        public struct Iterator: AsyncIteratorProtocol {
            let reader: FeedReader<Bool>
            let feed: Feed<Bool>

            public mutating func next() async -> Bool? { await reader.next() }
        }
    }

    final public var frequentPushesEnabled: Bool { false }

    final public var areActivitiesEnabled: Bool { ActivityCenter.shared.isEnabled }

    final public let activityEnablementUpdates: ActivityEnablementUpdates
    final public let frequentPushEnablementUpdates: FrequentPushEnablementUpdates

    public init() {
        activityEnablementUpdates = ActivityEnablementUpdates()
        frequentPushEnablementUpdates = FrequentPushEnablementUpdates()
    }
}

@_cdecl("gamebridge_activities_set_allowed")
public func gamebridgeActivitiesSetAllowed(_ allowed: Bool) {
    ActivityCenter.shared.setAllowed(allowed)
}

@_cdecl("gamebridge_activities_listen")
public func gamebridgeActivitiesListen(
    _ listener: (
        @convention(c) (
            UnsafePointer<CChar>, UnsafePointer<CChar>, Int32, UnsafePointer<CChar>, UnsafePointer<CChar>
        ) -> Void
    )?
) {
    ActivityCenter.shared.lock.lock()
    ActivityCenter.shared.listener = listener
    ActivityCenter.shared.lock.unlock()
}
