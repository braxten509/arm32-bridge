// Supplies dates to views that refresh on a schedule.
//
// Used by programs to show clocks and other changing values.
// Uses the screen's update clock to refresh views.
//
// Main parts, in order: schedules, date sequences, and the timeline view.

import Foundation

public enum TimelineScheduleMode: Hashable, Sendable {
    case normal
    case lowFrequency
}

public protocol TimelineSchedule {
    typealias Mode = TimelineScheduleMode
    associatedtype Entries: Sequence where Entries.Element == Date
    func entries(from startDate: Date, mode: Mode) -> Entries
}

private struct ScheduledDates: Sendable {
    var date: Date?
    let interval: TimeInterval

    mutating func next() -> Date? {
        guard let current = date else { return nil }
        let following = current.addingTimeInterval(interval)
        date = interval.isFinite && following > current ? following : nil
        return current
    }
}

public struct PeriodicTimelineSchedule: TimelineSchedule, Sendable {
    public struct Entries: Sequence, IteratorProtocol, Sendable {
        fileprivate var dates: ScheduledDates
        public mutating func next() -> Date? { return dates.next() }
    }

    private let startDate: Date
    private let interval: TimeInterval

    public init(from startDate: Date, by interval: TimeInterval) {
        self.startDate = startDate
        self.interval = interval
    }

    public func entries(from startDate: Date, mode: TimelineScheduleMode) -> Entries {
        guard interval.isFinite, interval > 0 else {
            return Entries(dates: ScheduledDates(date: nil, interval: interval))
        }
        let elapsed = startDate.timeIntervalSince(self.startDate)
        let steps = max(0, (elapsed / interval).rounded(.up))
        let first = self.startDate.addingTimeInterval(steps * interval)
        return Entries(dates: ScheduledDates(date: first, interval: interval))
    }
}

public struct EveryMinuteTimelineSchedule: TimelineSchedule, Sendable {
    public struct Entries: Sequence, IteratorProtocol, Sendable {
        fileprivate var dates: ScheduledDates
        public mutating func next() -> Date? { return dates.next() }
    }

    public init() {}

    public func entries(from startDate: Date, mode: TimelineScheduleMode) -> Entries {
        let minute = (startDate.timeIntervalSinceReferenceDate / 60).rounded(.up)
        return Entries(dates: ScheduledDates(date: Date(timeIntervalSinceReferenceDate: minute * 60), interval: 60))
    }
}

public struct ExplicitTimelineSchedule<Entries>: TimelineSchedule where Entries: Sequence, Entries.Element == Date {
    private let dates: Entries
    public init(_ dates: Entries) { self.dates = dates }
    public func entries(from startDate: Date, mode: TimelineScheduleMode) -> Entries { return dates }
}

public struct AnimationTimelineSchedule: TimelineSchedule, Sendable {
    public struct Entries: Sequence, IteratorProtocol, Sendable {
        fileprivate var dates: ScheduledDates
        public mutating func next() -> Date? { return dates.next() }
    }

    private let minimumInterval: Double?
    private let paused: Bool

    public init(minimumInterval: Double? = nil, paused: Bool = false) {
        self.minimumInterval = minimumInterval
        self.paused = paused
    }

    public func entries(from start: Date, mode: TimelineScheduleMode) -> Entries {
        let interval = max(mode == .lowFrequency ? 1 : 1.0 / 60, minimumInterval ?? 0)
        return Entries(dates: ScheduledDates(date: paused ? nil : start, interval: interval))
    }
}

extension TimelineSchedule where Self == PeriodicTimelineSchedule {
    public static func periodic(from startDate: Date, by interval: TimeInterval) -> Self {
        return Self(from: startDate, by: interval)
    }
}

extension TimelineSchedule where Self == EveryMinuteTimelineSchedule {
    public static var everyMinute: Self { return Self() }
}

extension TimelineSchedule where Self == AnimationTimelineSchedule {
    public static var animation: Self { return Self() }

    public static func animation(minimumInterval: Double? = nil, paused: Bool = false) -> Self {
        return Self(minimumInterval: minimumInterval, paused: paused)
    }
}

extension TimelineSchedule {
    public static func explicit<Dates>(_ dates: Dates) -> ExplicitTimelineSchedule<Dates>
    where Self == ExplicitTimelineSchedule<Dates>, Dates: Sequence, Dates.Element == Date {
        return ExplicitTimelineSchedule(dates)
    }
}

private final class TimelineDates<Schedule: TimelineSchedule> {
    let schedule: Schedule
    var iterator: Schedule.Entries.Iterator
    var current: Date
    var next: Date?

    init(_ schedule: Schedule, date: Date) {
        self.schedule = schedule
        iterator = schedule.entries(from: date, mode: .normal).makeIterator()
        current = date
        next = iterator.next()
    }

    func advance(to date: Date) {
        while let following = next, following <= date {
            current = following
            next = iterator.next()
            if let next, next <= following {
                self.next = nil
            }
        }
    }
}

public struct TimelineView<Schedule, Content> where Schedule: TimelineSchedule {
    public struct Context {
        public enum Cadence: Comparable, Hashable, Sendable {
            case live
            case seconds
            case minutes
        }

        public let date: Date
        public let cadence: Cadence
        fileprivate let invalidate: () -> Void

        public func invalidateTimelineContent() { invalidate() }
    }

    private let schedule: Schedule
    private let content: (Context) -> Content
}

public typealias TimelineViewDefaultContext = TimelineView<EveryMinuteTimelineSchedule, Never>.Context

extension TimelineView: View where Content: View {
    public typealias Body = Never

    @_disfavoredOverload
    nonisolated public init(_ schedule: Schedule, @ViewBuilder content: @escaping (Context) -> Content) {
        self.schedule = schedule
        self.content = content
    }

    nonisolated public init(
        _ schedule: Schedule, @ViewBuilder content: @escaping (TimelineViewDefaultContext) -> Content
    ) {
        self.init(schedule) { (context: Context) in
            let cadence: TimelineViewDefaultContext.Cadence
            switch context.cadence {
            case .live: cadence = .live
            case .seconds: cadence = .seconds
            case .minutes: cadence = .minutes
            }
            return content(.init(date: context.date, cadence: cadence, invalidate: context.invalidate))
        }
    }

    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            let value = view.value
            let now = Date()
            let dates: TimelineDates<Schedule>
            if let previous = node.kept["timeline dates"] as? TimelineDates<Schedule>,
                isSame(previous.schedule, value.schedule)
            {
                dates = previous
            } else {
                dates = TimelineDates(value.schedule, date: now)
                node.kept["timeline dates"] = dates
            }
            dates.advance(to: now)
            if dates.next != nil { node.updates.keepMoving(node) }
            let context = Context(date: dates.current, cadence: .live) { [weak node] in
                node?.kept["timeline dates"] = nil
                node?.becomeStale()
            }
            return make(node.reading { value.content(context) }, 0, inputs)
        }
    }
}
