// A live activity: started, changed, gone stale, ended and dismissed, as an iPhone does it.
//
// Used by apps with Live Activities, and by WidgetKit to draw them.
// Uses `activity_center.swift` for the switch, the file and the listener, and `activity_values.swift`.
//
// Main parts, in order: the running ones of one kind, the activity and its calls, its changes by the clock, and the
// async sequences.

import Foundation

/// The activities of one kind of attributes. Guarded by the center's lock.
final class ActivityRegistry<Attributes: ActivityAttributes>: @unchecked Sendable {
    var activities: [Activity<Attributes>] = []
    let started = Feed<Activity<Attributes>>()

    static var shared: ActivityRegistry<Attributes> {
        let center = ActivityCenter.shared
        center.lock.lock()
        defer { center.lock.unlock() }
        let key = ObjectIdentifier(Attributes.self)
        if let known = center.registries[key] as? ActivityRegistry<Attributes> { return known }
        let made = ActivityRegistry<Attributes>()
        center.registries[key] = made
        made.load()
        return made
    }

    var name: String { String(describing: Attributes.self) }

    private func load() {
        let decoder = JSONDecoder()
        for saved in ActivityCenter.shared.saved(of: name) {
            guard let attributes = try? decoder.decode(Attributes.self, from: saved.attributes),
                let state = try? decoder.decode(Attributes.ContentState.self, from: saved.state)
            else { continue }
            let activity = Activity<Attributes>(
                id: saved.id, attributes: attributes,
                content: ActivityContent(
                    state: state, staleDate: saved.staleDate, relevanceScore: saved.relevanceScore),
                started: saved.started)
            if let ended = saved.ended {
                activity.status = .ended
                activity.ended = ended
                activity.dismissal = saved.dismissal
            } else {
                // One that was scheduled waits for its time again; `follow` starts it if that has passed.
                activity.status = saved.start == nil ? .active : .pending
            }
            activity.start = saved.start
            activity.changedAt = saved.changedAt ?? .distantPast
            activities.append(activity)
        }
        for activity in activities { activity.follow() }
    }

    func save() {
        let encoder = JSONEncoder()
        let saved: [SavedActivity] = activities.compactMap { activity in
            guard let attributes = try? encoder.encode(activity.attributes),
                let state = try? encoder.encode(activity.current.state)
            else { return nil }
            return SavedActivity(
                id: activity.id, attributes: attributes, state: state, staleDate: activity.current.staleDate,
                relevanceScore: activity.current.relevanceScore, started: activity.started, ended: activity.ended,
                dismissal: activity.dismissal, start: activity.start, changedAt: activity.changedAt)
        }
        ActivityCenter.shared.save(saved, of: name)
    }
}

public class Activity<Attributes>: Identifiable where Attributes: ActivityAttributes {
    public typealias ContentState = Attributes.ContentState
    public typealias ID = String

    final public let id: String
    final public let attributes: Attributes

    // Everything below is guarded by the center's lock.
    var current: ActivityContent<Attributes.ContentState>
    var status: ActivityState = .active
    let started: Date
    var start: Date?
    var ended: Date?
    var dismissal: Date?
    var changedAt = Date.distantPast
    private var timer = 0

    private let contents = Feed<ActivityContent<Attributes.ContentState>>()
    private let states = Feed<ActivityState>()

    init(id: String, attributes: Attributes, content: ActivityContent<Attributes.ContentState>, started: Date) {
        self.id = id
        self.attributes = attributes
        self.current = content
        self.started = started
    }

    private func locked<Result>(_ work: () -> Result) -> Result {
        ActivityCenter.shared.lock.lock()
        defer { ActivityCenter.shared.lock.unlock() }
        return work()
    }

    // Starting.

    public static func request(
        attributes: Attributes, contentState: ContentState, pushType: PushType? = nil
    ) throws -> Activity<Attributes> {
        try begin(attributes, ActivityContent(state: contentState, staleDate: nil), start: nil)
    }

    public static func request(
        attributes: Attributes, content: ActivityContent<ContentState>, pushType: PushType? = nil
    ) throws -> Activity<Attributes> {
        try begin(attributes, content, start: nil)
    }

    public static func request(
        attributes: Attributes, content: ActivityContent<ContentState>, pushType: PushType? = nil, style: ActivityStyle
    ) throws -> Activity<Attributes> {
        try begin(attributes, content, start: nil)
    }

    public static func request(
        attributes: Attributes, content: ActivityContent<ContentState>, pushType: PushType? = nil, style: ActivityStyle,
        alertConfiguration: AlertConfiguration, start: Date
    ) throws -> Activity<Attributes> {
        try begin(attributes, content, start: start)
    }

    public static func request(
        attributes: Attributes, content: ActivityContent<ContentState>, pushType: PushType? = nil, style: ActivityStyle,
        alertConfiguration: AlertConfiguration, startDate: Date
    ) throws -> Activity<Attributes> {
        try begin(attributes, content, start: startDate)
    }

    private static func begin(
        _ attributes: Attributes, _ content: ActivityContent<ContentState>, start: Date?
    ) throws -> Activity<Attributes> {
        let center = ActivityCenter.shared
        guard center.isDeclared else { throw ActivityAuthorizationError.unsupportedTarget }
        guard center.isEnabled else { throw ActivityAuthorizationError.denied }
        let encoder = JSONEncoder()
        let size = try encoder.encode(attributes).count + encoder.encode(content.state).count
        guard size <= activitySizeLimit else { throw ActivityAuthorizationError.attributesTooLarge }
        let registry = ActivityRegistry<Attributes>.shared
        let now = Date()
        let activity = Activity(
            id: UUID().uuidString, attributes: attributes, content: content, started: max(start ?? now, now))
        center.lock.lock()
        if let start, start > now {
            activity.status = .pending
            activity.start = start
        }
        registry.activities.append(activity)
        registry.save()
        center.lock.unlock()
        activity.follow()
        activity.tell()
        registry.started.send(activity)
        return activity
    }

    // Reading.

    public static var activities: [Activity<Attributes>] {
        let registry = ActivityRegistry<Attributes>.shared
        ActivityCenter.shared.lock.lock()
        defer { ActivityCenter.shared.lock.unlock() }
        return registry.activities
    }

    public static var activityUpdates: Activity<Attributes>.ActivityUpdates { ActivityUpdates() }

    public var activityState: ActivityState { locked { status } }

    public var activityStateUpdates: Activity<Attributes>.ActivityStateUpdates { ActivityStateUpdates(activity: self) }

    public var contentState: ContentState { locked { current.state } }

    public var contentStateUpdates: Activity<Attributes>.ContentStateUpdates { ContentStateUpdates(activity: self) }

    public var content: ActivityContent<ContentState> { locked { current } }

    public var contentUpdates: Activity<Attributes>.ContentUpdates { ContentUpdates(activity: self) }

    // No push server is behind this phone, so there is never a token.
    public var pushToken: Data? { nil }

    public var pushTokenUpdates: Activity<Attributes>.PushTokenUpdates { PushTokenUpdates() }

    public static var pushToStartTokenUpdates: Activity<Attributes>.PushTokenUpdates { PushTokenUpdates() }

    public static var pushToStartToken: Data? { nil }

    func readContents() -> FeedReader<ActivityContent<ContentState>> { contents.listen(starting: [content]) }

    func readStates() -> FeedReader<ActivityState> { states.listen(starting: [activityState]) }

    // Changing.

    public func update(using contentState: ContentState) async {
        change(ActivityContent(state: contentState, staleDate: nil), at: Date())
    }

    public func update(_ content: ActivityContent<ContentState>) async {
        change(content, at: Date())
    }

    public func update(using contentState: ContentState, alertConfiguration: AlertConfiguration? = nil) async {
        change(ActivityContent(state: contentState, staleDate: nil), at: Date())
    }

    public func update(
        _ content: ActivityContent<ContentState>, alertConfiguration: AlertConfiguration? = nil
    ) async {
        change(content, at: Date())
    }

    public func update(
        _ content: ActivityContent<ContentState>, alertConfiguration: AlertConfiguration? = nil, timestamp: Date
    ) async {
        change(content, at: timestamp)
    }

    public func end(
        using contentState: ContentState? = nil, dismissalPolicy: ActivityUIDismissalPolicy = .default
    ) async {
        finish(contentState.map { ActivityContent(state: $0, staleDate: nil) }, dismissalPolicy, at: Date())
    }

    public func end(
        _ content: ActivityContent<ContentState>?, dismissalPolicy: ActivityUIDismissalPolicy = .default
    ) async {
        finish(content, dismissalPolicy, at: Date())
    }

    public func end(
        _ content: ActivityContent<ContentState>?, dismissalPolicy: ActivityUIDismissalPolicy = .default,
        timestamp: Date
    ) async {
        finish(content, dismissalPolicy, at: timestamp)
    }

    private func change(_ content: ActivityContent<ContentState>, at time: Date) {
        let applied = locked { () -> Bool in
            // A change older than the last one, or one for an ended activity, is dropped.
            guard status != .ended, status != .dismissed, time >= changedAt else { return false }
            changedAt = time
            current = content
            if status != .pending { status = .active }
            ActivityRegistry<Attributes>.shared.save()
            return true
        }
        guard applied else { return }
        contents.send(content)
        follow()
        tell()
    }

    private func finish(
        _ content: ActivityContent<ContentState>?, _ policy: ActivityUIDismissalPolicy, at time: Date
    ) {
        let outcome = locked { () -> (changed: Bool, content: Bool) in
            guard status != .dismissed, time >= changedAt else { return (false, false) }
            changedAt = time
            if let content { current = content }
            let wasRunning = status != .ended
            status = .ended
            let ending = ended ?? Date()
            ended = ending
            let latest = ending.addingTimeInterval(activityLingering)
            switch policy.kind {
            case .standard: dismissal = latest
            case .immediate: dismissal = ending
            case .after(let date): dismissal = min(date, latest)
            }
            ActivityRegistry<Attributes>.shared.save()
            return (wasRunning, content != nil)
        }
        if outcome.content, let content { contents.send(content) }
        if outcome.changed {
            states.send(.ended)
            tell()
        }
        follow()
    }

    // By the clock.

    /// Applies what the time has brought and waits for the next such moment.
    func follow() {
        var news: [ActivityState] = []
        var wait: TimeInterval?
        let turn = locked { () -> Int in
            let now = Date()
            if status == .pending, let start, start <= now {
                status = .active
                news.append(.active)
            }
            if status == .active || status == .stale, now >= started.addingTimeInterval(activityLifetime) {
                status = .ended
                ended = started.addingTimeInterval(activityLifetime)
                dismissal = started.addingTimeInterval(activityLifetime + activityLingering)
                news.append(.ended)
            }
            if status == .active, let stale = current.staleDate, stale <= now {
                status = .stale
                news.append(.stale)
            }
            if status == .ended, let dismissal, dismissal <= now {
                status = .dismissed
                news.append(.dismissed)
                let registry = ActivityRegistry<Attributes>.shared
                registry.activities.removeAll { $0 === self }
                registry.save()
            }
            let moment: Date? =
                switch status {
                case .pending: start
                case .active:
                    min(current.staleDate ?? .distantFuture, started.addingTimeInterval(activityLifetime))
                case .stale: started.addingTimeInterval(activityLifetime)
                case .ended: dismissal
                case .dismissed: nil
                }
            wait = moment.map { max($0.timeIntervalSince(now), 0.001) }
            timer += 1
            return timer
        }
        for state in news { states.send(state) }
        if !news.isEmpty { tell() }
        if news.contains(.dismissed) {
            // Nothing more can happen to it.
            states.finish()
            contents.finish()
        }
        if let wait {
            DispatchQueue.global().asyncAfter(deadline: .now() + wait) { [self] in
                if locked({ timer == turn }) { follow() }
            }
        }
    }

    private func tell() {
        let (state, content) = locked { (status, current.state) }
        let encoder = JSONEncoder()
        guard let attributes = try? encoder.encode(attributes), let content = try? encoder.encode(content) else {
            return
        }
        ActivityCenter.shared.tell(
            type: String(describing: Attributes.self), id: id, state: state, attributes: attributes, content: content)
    }
}

extension Activity {
    public struct ActivityUpdates: AsyncSequence {
        public typealias Element = Activity<Attributes>

        public func makeAsyncIterator() -> Iterator {
            let registry = ActivityRegistry<Attributes>.shared
            return Iterator(reader: registry.started.listen(starting: Activity<Attributes>.activities))
        }

        public struct Iterator: AsyncIteratorProtocol {
            let reader: FeedReader<Activity<Attributes>>

            public func next() async -> Activity<Attributes>? { await reader.next() }
        }
    }

    public struct ActivityStateUpdates: AsyncSequence {
        public typealias Element = ActivityState
        let activity: Activity<Attributes>

        public func makeAsyncIterator() -> Iterator { Iterator(reader: activity.readStates()) }

        public struct Iterator: AsyncIteratorProtocol, Sendable {
            let reader: FeedReader<ActivityState>

            public func next() async -> ActivityState? { await reader.next() }
        }
    }

    public struct ContentStateUpdates: AsyncSequence {
        public typealias Element = Attributes.ContentState
        let activity: Activity<Attributes>

        public func makeAsyncIterator() -> Iterator { Iterator(reader: activity.readContents()) }

        public struct Iterator: AsyncIteratorProtocol {
            let reader: FeedReader<ActivityContent<Attributes.ContentState>>

            public func next() async -> Attributes.ContentState? { await reader.next()?.state }
        }
    }

    public struct ContentUpdates: AsyncSequence {
        public typealias Element = ActivityContent<Attributes.ContentState>
        let activity: Activity<Attributes>

        public func makeAsyncIterator() -> Iterator { Iterator(reader: activity.readContents()) }

        public struct Iterator: AsyncIteratorProtocol {
            let reader: FeedReader<ActivityContent<Attributes.ContentState>>

            public func next() async -> ActivityContent<Attributes.ContentState>? { await reader.next() }
        }
    }

    public struct PushTokenUpdates: AsyncSequence {
        public typealias Element = Data

        public func makeAsyncIterator() -> Iterator {
            let feed = Feed<Data>()
            return Iterator(reader: feed.listen(), feed: feed)
        }

        /// Waits for a token that never comes, until the task is cancelled.
        public struct Iterator: AsyncIteratorProtocol {
            let reader: FeedReader<Data>
            let feed: Feed<Data>

            public func next() async -> Data? { await reader.next() }
        }
    }
}
