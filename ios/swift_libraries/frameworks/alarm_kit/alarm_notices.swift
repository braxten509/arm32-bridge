// The local notifications that ring an alarm, their two buttons, and hearing which one was pressed.
//
// Used by `alarm_book.swift`.
// Uses UserNotifications; the app's own notification delegate still hears everything that isn't an alarm.
//
// Main parts, in order: adding and removing an alarm's notifications, then the delegate in front of the app's.

import Foundation
import UserNotifications

enum AlarmNotices {
    private static let prefix = "gamebridge.alarm."
    private static let stopAction = "gamebridge.alarm.stop"
    private static let secondaryAction = "gamebridge.alarm.secondary"
    /// Adding and removing run here one after another, so no change of the categories overwrites another.
    private static let changes = DispatchQueue(label: "gamebridge.alarm.notices")
    /// The alarms' own buttons by category, used on `changes` alone.
    nonisolated(unsafe) private static var buttons: [String: UNNotificationCategory] = [:]

    /// Apple's number of a weekday: Sunday is 1.
    static func number(of day: Locale.Weekday) -> Int {
        let order: [Locale.Weekday] = [.sunday, .monday, .tuesday, .wednesday, .thursday, .friday, .saturday]
        return (order.firstIndex(of: day) ?? 0) + 1
    }

    /// Every name an alarm's notifications can have: one, or one per weekday.
    private static func names(_ id: UUID) -> [String] {
        [prefix + id.uuidString] + (1...7).map { prefix + id.uuidString + ".\($0)" }
    }

    static func remove(_ id: UUID) {
        changes.async {
            let center = UNUserNotificationCenter.current()
            center.removePendingNotificationRequests(withIdentifiers: names(id))
            center.removeDeliveredNotifications(withIdentifiers: names(id))
        }
    }

    static func add(_ alarm: SavedAlarm) {
        let center = UNUserNotificationCenter.current()
        AlarmResponder.shared.stand(before: center)
        changes.async {
            let category = prefix + alarm.id.uuidString
            // The buttons are there before the first notification that names them.
            register(category, for: alarm, in: center)
            let content = UNMutableNotificationContent()
            content.title = alarm.title
            content.categoryIdentifier = category
            var about = ["gamebridgeAlarm": alarm.id.uuidString]
            about["gamebridgeRing"] = alarm.token?.uuidString
            content.userInfo = about
            content.sound = alarm.soundName.map { UNNotificationSound(named: UNNotificationSoundName($0)) } ?? .default
            for (name, trigger) in triggers(for: alarm) {
                center.add(UNNotificationRequest(identifier: name, content: content, trigger: trigger)) { _ in }
            }
        }
    }

    private static func triggers(for alarm: SavedAlarm) -> [(String, UNNotificationTrigger)] {
        let name = prefix + alarm.id.uuidString
        // A weekly alarm that is waiting repeats by itself; a countdown rings once.
        if alarm.state == .scheduled, case .relative(let relative)? = alarm.schedule,
            case .weekly(let days) = relative.repeats, !days.isEmpty
        {
            return days.map { day in
                var when = DateComponents()
                when.hour = relative.time.hour
                when.minute = relative.time.minute
                when.weekday = number(of: day)
                let trigger = UNCalendarNotificationTrigger(dateMatching: when, repeats: true)
                return ("\(name).\(number(of: day))", trigger)
            }
        }
        let seconds = max(alarm.fireDate?.timeIntervalSinceNow ?? 1, 1)
        return [(name, UNTimeIntervalNotificationTrigger(timeInterval: seconds, repeats: false))]
    }

    /// Adds the alarm's buttons to the app's own categories, which must stay.
    private static func register(_ name: String, for alarm: SavedAlarm, in center: UNUserNotificationCenter) {
        var actions = [UNNotificationAction(identifier: stopAction, title: alarm.stopTitle, options: [.destructive])]
        if let title = alarm.secondaryTitle {
            let options: UNNotificationActionOptions = alarm.secondaryCountsDown ? [] : [.foreground]
            actions.append(UNNotificationAction(identifier: secondaryAction, title: title, options: options))
        }
        let category = UNNotificationCategory(
            identifier: name, actions: actions, intentIdentifiers: [], options: [.customDismissAction])
        buttons[name] = category
        let ours = buttons
        let read = DispatchSemaphore(value: 0)
        center.getNotificationCategories { present in
            let kept = present.filter { ours[$0.identifier] == nil }
            center.setNotificationCategories(kept.union(ours.values))
            read.signal()
        }
        // The next change waits for this one; a system that never answers holds it up only this long.
        _ = read.wait(timeout: .now() + 5)
    }

    /// The alarm a notification is for, if it is one of these.
    static func alarm(of request: UNNotificationRequest) -> UUID? {
        (request.content.userInfo["gamebridgeAlarm"] as? String).flatMap(UUID.init(uuidString:))
    }

    static func answer(_ response: UNNotificationResponse, for id: UUID) {
        let stopButton: Bool
        switch response.actionIdentifier {
        case secondaryAction: stopButton = false
        case stopAction, UNNotificationDismissActionIdentifier: stopButton = true
        default: return
        }
        let ring = response.notification.request.content.userInfo["gamebridgeRing"] as? String
        AlarmBook.shared.pressed(
            id, token: ring.flatMap(UUID.init(uuidString:)), at: response.notification.date, stopButton: stopButton)
    }
}

/// Stands in front of the app's notification delegate to hear the alarms' buttons.
final class AlarmResponder: NSObject, UNUserNotificationCenterDelegate, @unchecked Sendable {
    static let shared = AlarmResponder()

    private weak var app: (any UNUserNotificationCenterDelegate)?

    func stand(before center: UNUserNotificationCenter) {
        if center.delegate === self { return }
        app = center.delegate
        center.delegate = self
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        if AlarmNotices.alarm(of: notification.request) != nil {
            completionHandler([.banner, .list, .sound])
        } else if let app, app.responds(
            to: #selector(UNUserNotificationCenterDelegate.userNotificationCenter(_:willPresent:withCompletionHandler:))
        ) {
            app.userNotificationCenter?(center, willPresent: notification, withCompletionHandler: completionHandler)
        } else {
            completionHandler([])
        }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        if let id = AlarmNotices.alarm(of: response.notification.request) {
            AlarmNotices.answer(response, for: id)
            completionHandler()
        } else if let app, app.responds(
            to: #selector(UNUserNotificationCenterDelegate.userNotificationCenter(_:didReceive:withCompletionHandler:)))
        {
            app.userNotificationCenter?(center, didReceive: response, withCompletionHandler: completionHandler)
        } else {
            completionHandler()
        }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter, openSettingsFor notification: UNNotification?
    ) {
        app?.userNotificationCenter?(center, openSettingsFor: notification)
    }
}
