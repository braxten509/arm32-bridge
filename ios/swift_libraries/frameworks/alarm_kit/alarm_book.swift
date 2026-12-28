// The alarms an app has set: what each is doing, when it rings next, and telling the app when that changes.
//
// Used by `alarm_manager.swift`, and by `alarm_notices.swift` for the buttons of a ringing alarm.
// Uses the alarm values, and `alarm_notices.swift` to make and remove the notifications.
//
// Main parts, in order: a kept alarm, permission, the calls, ringing times, then saving and the streams.

import AppIntents
import Foundation
import UserNotifications

/// One alarm, as it is written to the app's Library.
struct SavedAlarm: Codable {
    var id: UUID
    var title: String
    var stopTitle = "Stop"
    var secondaryTitle: String?
    var secondaryCountsDown = false
    var soundName: String?
    var schedule: Alarm.Schedule?
    var countdownDuration: Alarm.CountdownDuration?
    var state = Alarm.State.scheduled
    /// When it rings next; none while paused.
    var fireDate: Date?
    /// The seconds still to count, while paused.
    var remaining: TimeInterval?
    /// Names the notifications made last, so that an answer to older ones is ignored.
    var token: UUID?
    /// When the last answered ring of these notifications came; a repeating one rings again later.
    var answeredRing: Date?

    mutating func renewToken() {
        token = UUID()
        answeredRing = nil
    }

    init(id: UUID, title: String) {
        self.id = id
        self.title = title
    }

    func alarm(at now: Date) -> Alarm {
        var shown = state
        if let fireDate, fireDate <= now { shown = .alerting }
        return Alarm(id: id, schedule: schedule, countdownDuration: countdownDuration, state: shown)
    }
}

/// What an alarm's buttons run; kept only while the app runs, as intents can't be written down.
struct AlarmIntents {
    let stop: (any LiveActivityIntent)?
    let secondary: (any LiveActivityIntent)?
}

final class AlarmBook: @unchecked Sendable {
    static let shared = AlarmBook()

    /// iOS holds no more than this many notifications of one app.
    private static let limit = 64
    /// The longest one wait for a ring; a farther one is waited for again.
    private static let longestWait: TimeInterval = 86_400

    private let lock = NSRecursiveLock()
    private var saved: [UUID: SavedAlarm] = [:]
    private var intents: [UUID: AlarmIntents] = [:]
    private var granted = AlarmManager.AuthorizationState.notDetermined
    private var alarmListeners: [UUID: AsyncStream<[Alarm]>.Continuation] = [:]
    private var permissionListeners: [UUID: AsyncStream<AlarmManager.AuthorizationState>.Continuation] = [:]
    private var wake: Task<Void, Never>?

    private let permissionKey = "GameBridgeAlarmsAllowed"
    private let file = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("gamebridge_alarms.plist")

    private init() {
        if let data = try? Data(contentsOf: file),
            let kept = try? PropertyListDecoder().decode([SavedAlarm].self, from: data)
        {
            for alarm in kept { saved[alarm.id] = alarm }
        }
        if let allowed = UserDefaults.standard.object(forKey: permissionKey) as? Bool {
            granted = allowed ? .authorized : .denied
        }
        scheduleWake()
    }

    var permission: AlarmManager.AuthorizationState {
        lock.lock()
        defer { lock.unlock() }
        return granted
    }

    @discardableResult
    func answered(_ allowed: Bool) -> AlarmManager.AuthorizationState {
        lock.lock()
        let state: AlarmManager.AuthorizationState = allowed ? .authorized : .denied
        let changed = granted != state
        granted = state
        UserDefaults.standard.set(allowed, forKey: permissionKey)
        let told = changed ? Array(permissionListeners.values) : []
        lock.unlock()
        for listener in told { listener.yield(state) }
        return state
    }

    /// The person may take the permission away in Settings after it was given.
    func watchSettings() {
        // Alarms kept from an earlier run still need their buttons heard.
        lock.lock()
        let kept = !saved.isEmpty
        lock.unlock()
        if kept { AlarmResponder.shared.stand(before: UNUserNotificationCenter.current()) }
        UNUserNotificationCenter.current().getNotificationSettings { settings in
            let status = settings.authorizationStatus
            if status == .denied, self.permission == .authorized { self.answered(false) }
        }
    }

    var alarms: [Alarm] {
        lock.lock()
        defer { lock.unlock() }
        let now = Date()
        return saved.values.sorted { $0.id.uuidString < $1.id.uuidString }.map { $0.alarm(at: now) }
    }

    func add(_ alarm: SavedAlarm, intents actions: AlarmIntents) throws -> Alarm {
        var alarm = alarm
        var times = [alarm.countdownDuration?.preAlert, alarm.countdownDuration?.postAlert].compactMap { $0 }
        if case .fixed(let date)? = alarm.schedule { times.append(date.timeIntervalSinceReferenceDate) }
        guard times.allSatisfy(\.isFinite) else {
            throw AlarmManager.refusal(6, "The alarm's time is not a finite number.")
        }
        lock.lock()
        defer { lock.unlock() }
        if saved[alarm.id] == nil, saved.count >= Self.limit { throw AlarmManager.AlarmError.maximumLimitReached }
        if let old = saved[alarm.id] { AlarmNotices.remove(old.id) }
        let now = Date()
        if alarm.schedule == nil, let seconds = alarm.countdownDuration?.preAlert {
            alarm.state = .countdown
            alarm.fireDate = now.addingTimeInterval(seconds)
        } else {
            alarm.fireDate = nextRing(alarm.schedule, after: now) ?? now
        }
        alarm.renewToken()
        saved[alarm.id] = alarm
        intents[alarm.id] = actions
        AlarmNotices.add(alarm)
        changed()
        return alarm.alarm(at: now)
    }

    private func found(_ id: UUID) throws -> SavedAlarm {
        guard let alarm = saved[id] else {
            throw AlarmManager.refusal(2, "There is no alarm with this identifier.")
        }
        return alarm
    }

    private func keep(_ alarm: SavedAlarm) {
        var alarm = alarm
        alarm.renewToken()
        saved[alarm.id] = alarm
        AlarmNotices.remove(alarm.id)
        if alarm.fireDate != nil { AlarmNotices.add(alarm) }
        changed()
    }

    /// Starts the countdown that follows a ring, as the repeat button does.
    func countDown(_ id: UUID) throws {
        lock.lock()
        defer { lock.unlock() }
        var alarm = try found(id)
        guard let seconds = alarm.countdownDuration?.postAlert ?? alarm.countdownDuration?.preAlert else {
            throw AlarmManager.refusal(3, "The alarm has no countdown.")
        }
        alarm.state = .countdown
        alarm.fireDate = Date().addingTimeInterval(seconds)
        alarm.remaining = nil
        keep(alarm)
    }

    func pause(_ id: UUID) throws {
        lock.lock()
        defer { lock.unlock() }
        var alarm = try found(id)
        guard alarm.state == .countdown, let fireDate = alarm.fireDate, fireDate > Date() else {
            throw AlarmManager.refusal(4, "The alarm is not counting down.")
        }
        alarm.state = .paused
        alarm.remaining = fireDate.timeIntervalSinceNow
        alarm.fireDate = nil
        keep(alarm)
    }

    func resume(_ id: UUID) throws {
        lock.lock()
        defer { lock.unlock() }
        var alarm = try found(id)
        guard alarm.state == .paused, let remaining = alarm.remaining else {
            throw AlarmManager.refusal(5, "The alarm is not paused.")
        }
        alarm.state = .countdown
        alarm.fireDate = Date().addingTimeInterval(remaining)
        alarm.remaining = nil
        keep(alarm)
    }

    /// Ends a ring: an alarm that repeats waits for its next day, any other is over.
    func stop(_ id: UUID) throws {
        lock.lock()
        defer { lock.unlock() }
        var alarm = try found(id)
        if case .relative(let relative)? = alarm.schedule, case .weekly(let days) = relative.repeats, !days.isEmpty {
            alarm.state = .scheduled
            alarm.fireDate = nextRing(alarm.schedule, after: Date())
            alarm.remaining = nil
            keep(alarm)
        } else {
            try cancel(id)
        }
    }

    func cancel(_ id: UUID) throws {
        lock.lock()
        defer { lock.unlock() }
        _ = try found(id)
        saved[id] = nil
        intents[id] = nil
        AlarmNotices.remove(id)
        changed()
    }

    /// The person pressed the stop button, or the other one, of the ring that came at `date`. A second answer to
    /// the same ring, or one to notifications since replaced, does nothing.
    func pressed(_ id: UUID, token: UUID?, at date: Date, stopButton: Bool) {
        lock.lock()
        guard var alarm = saved[id], alarm.token == token, alarm.answeredRing.map({ date > $0 }) ?? true else {
            lock.unlock()
            return
        }
        alarm.answeredRing = date
        saved[id] = alarm
        let actions = intents[id]
        if stopButton {
            try? stop(id)
        } else if alarm.secondaryCountsDown {
            try? countDown(id)
        }
        // A repeating alarm that was only answered keeps its notifications; the answer is written down too.
        changed()
        lock.unlock()
        if let intent = stopButton ? actions?.stop : actions?.secondary {
            Task { try? await run(intent) }
        }
    }

    private func run(_ intent: some AppIntent) async throws {
        _ = try await _gamebridgePerform(intent)
    }

    private func nextRing(_ schedule: Alarm.Schedule?, after now: Date) -> Date? {
        switch schedule {
        case .fixed(let date)?:
            return date
        case .relative(let relative)?:
            var wanted = DateComponents()
            wanted.hour = relative.time.hour
            wanted.minute = relative.time.minute
            var days: [Locale.Weekday] = []
            if case .weekly(let chosen) = relative.repeats { days = chosen }
            let weekdays: [Int?] = days.isEmpty ? [nil] : days.map { AlarmNotices.number(of: $0) }
            let calendar = Calendar.current
            let times = weekdays.compactMap { weekday -> Date? in
                var match = wanted
                match.weekday = weekday
                return calendar.nextDate(after: now, matching: match, matchingPolicy: .nextTime)
            }
            return times.min()
        case nil:
            return nil
        }
    }

    /// Writes the alarms down, tells who listens, and waits for the next ring.
    private func changed() {
        if let data = try? PropertyListEncoder().encode(Array(saved.values)) {
            try? data.write(to: file, options: .atomic)
        }
        let list = alarms
        for listener in alarmListeners.values { listener.yield(list) }
        scheduleWake()
    }

    private func scheduleWake() {
        wake?.cancel()
        let now = Date()
        let next = saved.values.compactMap(\.fireDate).filter { $0 > now }.min()
        guard let next else {
            wake = nil
            return
        }
        let seconds = min(next.timeIntervalSince(now), Self.longestWait)
        wake = Task.detached { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
            guard !Task.isCancelled else { return }
            self?.rang()
        }
    }

    private func rang() {
        lock.lock()
        defer { lock.unlock() }
        let list = alarms
        for listener in alarmListeners.values { listener.yield(list) }
        scheduleWake()
    }

    /// The alarms now, then every change of them.
    func alarmStream() -> AsyncStream<[Alarm]> {
        AsyncStream { continuation in
            let number = UUID()
            lock.lock()
            alarmListeners[number] = continuation
            continuation.yield(alarms)
            lock.unlock()
            continuation.onTermination = { [weak self] _ in self?.forget(number) }
        }
    }

    /// The permission now, then every change of it.
    func permissionStream() -> AsyncStream<AlarmManager.AuthorizationState> {
        AsyncStream { continuation in
            let number = UUID()
            lock.lock()
            permissionListeners[number] = continuation
            continuation.yield(granted)
            lock.unlock()
            continuation.onTermination = { [weak self] _ in self?.forget(number) }
        }
    }

    private func forget(_ number: UUID) {
        lock.lock()
        alarmListeners[number] = nil
        permissionListeners[number] = nil
        lock.unlock()
    }
}
