// The alarm manager: alarms are local notifications, and their states are kept by the app itself.
//
// Used by apps that set alarms or timers.
// Uses the alarm values, ActivityKit's alert sounds, AppIntents' intents, `alarm_book.swift` and
// `alarm_notices.swift`.
//
// Main parts, in order: errors and states, the configuration, permission, the calls, then the two streams.

import ActivityKit
import AppIntents
import Foundation
import UserNotifications

public class AlarmManager {
    public enum AlarmError: Swift.Error {
        case maximumLimitReached
    }

    public enum AuthorizationState: Codable, Sendable {
        case notDetermined
        case denied
        case authorized
    }

    public struct AlarmConfiguration<Metadata> where Metadata: AlarmMetadata {
        let countdownDuration: Alarm.CountdownDuration?
        let schedule: Alarm.Schedule?
        let attributes: AlarmAttributes<Metadata>
        let stopIntent: (any LiveActivityIntent)?
        let secondaryIntent: (any LiveActivityIntent)?
        let soundName: String?

        init(
            made duration: Alarm.CountdownDuration?, _ schedule: Alarm.Schedule?,
            _ attributes: AlarmAttributes<Metadata>, _ stop: (any LiveActivityIntent)?,
            _ secondary: (any LiveActivityIntent)?, _ sound: AlertConfiguration.AlertSound
        ) {
            countdownDuration = duration
            self.schedule = schedule
            self.attributes = attributes
            stopIntent = stop
            secondaryIntent = secondary
            soundName = sound._gamebridgeName
        }

        public init(
            countdownDuration: Alarm.CountdownDuration? = nil, schedule: Alarm.Schedule? = nil,
            attributes: AlarmAttributes<Metadata>, stopIntent: (any LiveActivityIntent)? = nil,
            secondaryIntent: (any LiveActivityIntent)? = nil, sound: AlertConfiguration.AlertSound = .default
        ) {
            self.init(made: countdownDuration, schedule, attributes, stopIntent, secondaryIntent, sound)
        }

        public static func timer(
            duration: TimeInterval, attributes: AlarmAttributes<Metadata>,
            stopIntent: (any LiveActivityIntent)? = nil, secondaryIntent: (any LiveActivityIntent)? = nil,
            sound: AlertConfiguration.AlertSound = .default
        ) -> AlarmConfiguration<Metadata> {
            AlarmConfiguration<Metadata>(
                made: Alarm.CountdownDuration(preAlert: duration, postAlert: nil), nil, attributes, stopIntent,
                secondaryIntent, sound)
        }

        public static func alarm(
            schedule: Alarm.Schedule? = nil, attributes: AlarmAttributes<Metadata>,
            stopIntent: (any LiveActivityIntent)? = nil, secondaryIntent: (any LiveActivityIntent)? = nil,
            sound: AlertConfiguration.AlertSound = .default
        ) -> AlarmConfiguration<Metadata> {
            AlarmConfiguration<Metadata>(made: nil, schedule, attributes, stopIntent, secondaryIntent, sound)
        }
    }

    public static let shared = AlarmManager()

    private init() {
        AlarmBook.shared.watchSettings()
    }

    static func refusal(_ code: Int, _ words: String) -> NSError {
        NSError(domain: "com.apple.AlarmKit", code: code, userInfo: [NSLocalizedDescriptionKey: words])
    }

    public var authorizationState: AuthorizationState { AlarmBook.shared.permission }

    public func requestAuthorization() async throws -> AuthorizationState {
        let allowed = (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]))
        return AlarmBook.shared.answered(allowed ?? false)
    }

    public func schedule<Metadata: AlarmMetadata>(
        id: Alarm.ID, configuration: AlarmConfiguration<Metadata>
    ) async throws -> Alarm {
        // The system asks on the first alarm when the app has not.
        var state = authorizationState
        if state == .notDetermined { state = try await requestAuthorization() }
        guard state == .authorized else { throw Self.refusal(1, "Alarms are not allowed for this app.") }
        let presentation = configuration.attributes.presentation
        var saved = SavedAlarm(id: id, title: String(localized: presentation.alert.title))
        saved.schedule = configuration.schedule
        saved.countdownDuration = configuration.countdownDuration
        saved.stopTitle = String(localized: presentation.alert.stopButton.text)
        saved.secondaryTitle = presentation.alert.secondaryButton.map { String(localized: $0.text) }
        saved.secondaryCountsDown = presentation.alert.secondaryButtonBehavior == .countdown
        saved.soundName = configuration.soundName
        let intents = AlarmIntents(stop: configuration.stopIntent, secondary: configuration.secondaryIntent)
        return try AlarmBook.shared.add(saved, intents: intents)
    }

    public func countdown(id: Alarm.ID) throws { try AlarmBook.shared.countDown(id) }
    public func cancel(id: Alarm.ID) throws { try AlarmBook.shared.cancel(id) }
    public func stop(id: Alarm.ID) throws { try AlarmBook.shared.stop(id) }
    public func pause(id: Alarm.ID) throws { try AlarmBook.shared.pause(id) }
    public func resume(id: Alarm.ID) throws { try AlarmBook.shared.resume(id) }

    public var alarms: [Alarm] {
        get throws { AlarmBook.shared.alarms }
    }

    public var alarmUpdates: some AsyncSequence<[Alarm], Never> {
        AlarmUpdates()
    }

    public var authorizationUpdates: some AsyncSequence<AuthorizationState, Never> {
        AlarmAuthorizationStateUpdates()
    }

    public struct AlarmUpdates: AsyncSequence {
        public typealias Element = [Alarm]

        public func makeAsyncIterator() -> Iterator {
            Iterator(base: AlarmBook.shared.alarmStream().makeAsyncIterator())
        }

        public struct Iterator: AsyncIteratorProtocol {
            var base: AsyncStream<[Alarm]>.AsyncIterator

            public mutating func next() async -> AlarmUpdates.Element? { await base.next() }
        }
    }

    public struct AlarmAuthorizationStateUpdates: AsyncSequence {
        public typealias Element = AlarmManager.AuthorizationState

        public func makeAsyncIterator() -> Iterator {
            Iterator(base: AlarmBook.shared.permissionStream().makeAsyncIterator())
        }

        public struct Iterator: AsyncIteratorProtocol {
            var base: AsyncStream<AlarmManager.AuthorizationState>.AsyncIterator

            public mutating func next() async -> AlarmManager.AuthorizationState? { await base.next() }
        }
    }
}

/// The forms that also name the app's entity an alarm is about.
extension AlarmManager.AlarmConfiguration {
    public init(
        countdownDuration: Alarm.CountdownDuration? = nil, schedule: Alarm.Schedule? = nil,
        attributes: AlarmAttributes<Metadata>, appEntityIdentifier: EntityIdentifier? = nil,
        stopIntent: (any LiveActivityIntent)? = nil, secondaryIntent: (any LiveActivityIntent)? = nil,
        sound: AlertConfiguration.AlertSound = .default
    ) {
        self.init(made: countdownDuration, schedule, attributes, stopIntent, secondaryIntent, sound)
    }

    public static func timer(
        duration: TimeInterval, attributes: AlarmAttributes<Metadata>, appEntityIdentifier: EntityIdentifier? = nil,
        stopIntent: (any LiveActivityIntent)? = nil, secondaryIntent: (any LiveActivityIntent)? = nil,
        sound: AlertConfiguration.AlertSound = .default
    ) -> AlarmManager.AlarmConfiguration<Metadata> {
        AlarmManager.AlarmConfiguration<Metadata>(
            made: Alarm.CountdownDuration(preAlert: duration, postAlert: nil), nil, attributes, stopIntent,
            secondaryIntent, sound)
    }

    public static func alarm(
        schedule: Alarm.Schedule? = nil, attributes: AlarmAttributes<Metadata>,
        appEntityIdentifier: EntityIdentifier? = nil, stopIntent: (any LiveActivityIntent)? = nil,
        secondaryIntent: (any LiveActivityIntent)? = nil, sound: AlertConfiguration.AlertSound = .default
    ) -> AlarmManager.AlarmConfiguration<Metadata> {
        AlarmManager.AlarmConfiguration<Metadata>(
            made: nil, schedule, attributes, stopIntent, secondaryIntent, sound)
    }
}

extension AlarmManager.AlarmError: Equatable {}
extension AlarmManager.AlarmError: Hashable {}
extension AlarmManager.AuthorizationState: Equatable {}
extension AlarmManager.AuthorizationState: Hashable {}
