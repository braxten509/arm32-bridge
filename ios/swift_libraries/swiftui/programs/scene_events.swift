// Connects incoming app events to visible views and running scenes.
//
// Used by app delegates, link handlers, and user activities.
// Uses UIKit and the graph's lifetime hooks.
//
// Main parts, in order: callbacks, view handlers, activities, and background delivery.

import Foundation
import UIKit

private let linkEvent = Notification.Name("SwiftUI incoming URL")
private let activityEvent = Notification.Name("SwiftUI incoming user activity")
private let sessionEvent = Notification.Name("SwiftUI background URL session")

@MainActor
func deliverURL(_ url: URL) -> Bool { return deliverEvent(linkEvent, url) }

@MainActor
func deliverActivity(_ activity: NSUserActivity) -> Bool { return deliverEvent(activityEvent, activity) }

@MainActor
func deliverSession(_ name: String, _ finished: @escaping () -> Void) -> Bool {
    return deliverEvent(sessionEvent, BackgroundSessionEvent(name: name, finished: finished))
}

@MainActor
private func deliverEvent<Value>(_ notification: Notification.Name, _ value: Value) -> Bool {
    let event = IncomingEvent(value: value)
    NotificationCenter.default.post(name: notification, object: event)
    return event.handled
}

private final class IncomingEvent<Value>: NSObject {
    let value: Value
    var handled = false
    init(value: Value) { self.value = value }
}

private final class EventListener<Value> {
    var run: (Value) -> Bool
    private var token: NSObjectProtocol?

    init(_ name: Notification.Name, _ run: @escaping (Value) -> Bool) {
        self.run = run
        token = NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
            if let event = note.object as? IncomingEvent<Value>, self?.run(event.value) == true {
                event.handled = true
            }
        }
    }

    deinit { if let token { NotificationCenter.default.removeObserver(token) } }
}

private nonisolated struct ViewEvent<Value>: ViewModifier {
    let name: Notification.Name
    let run: (Value) -> Bool
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let event = modifier.value
        let filter = inputs.environment[ExternalEventsKey.self]
        let run: (Value) -> Bool = { value in
            if let url = value as? URL, !filter.accepts(url.absoluteString) { return false }
            if let activity = value as? NSUserActivity,
                !filter.accepts(activity.webpageURL?.absoluteString ?? activity.activityType)
            {
                return false
            }
            return event.run(value)
        }
        if let listener = inputs.node.kept["incoming event"] as? EventListener<Value> {
            listener.run = run
        } else {
            inputs.node.kept["incoming event"] = EventListener(event.name, run)
        }
        return body(_Graph(), inputs)
    }
}

extension View {
    nonisolated public func onOpenURL(perform action: @escaping (URL) -> Void) -> some View {
        return modifier(
            ViewEvent(name: linkEvent) { (url: URL) in
                action(url)
                return true
            })
    }

    @MainActor @preconcurrency
    public func onOpenURL(prefersInApp: Bool) -> some View {
        return transformEnvironment(\.openURL) { $0.prefersInApp = prefersInApp }
    }

    nonisolated public func onContinueUserActivity(
        _ activityType: String, perform action: @escaping (NSUserActivity) -> Void
    ) -> some View {
        return modifier(
            ViewEvent(name: activityEvent) { (activity: NSUserActivity) in
                guard activity.activityType == activityType else { return false }
                action(activity)
                return true
            })
    }

    nonisolated public func userActivity(
        _ activityType: String, isActive: Bool = true, _ update: @escaping (NSUserActivity) -> Void
    ) -> some View {
        return modifier(ActivityWriter(type: activityType, active: isActive, change: update))
    }

    nonisolated public func userActivity<Payload>(
        _ activityType: String, element: Payload?, _ update: @escaping (Payload, NSUserActivity) -> Void
    ) -> some View {
        return userActivity(activityType, isActive: element != nil) {
            if let element { update(element, $0) }
        }
    }
}

private final class PublishedActivity: NSObject, NSUserActivityDelegate {
    let activity: NSUserActivity
    var change: (NSUserActivity) -> Void

    init(_ type: String, _ change: @escaping (NSUserActivity) -> Void) {
        activity = NSUserActivity(activityType: type)
        self.change = change
        super.init()
        activity.delegate = self
    }

    func userActivityWillSave(_ userActivity: NSUserActivity) { change(userActivity) }
    deinit { activity.invalidate() }
}

private nonisolated struct ActivityWriter: ViewModifier {
    let type: String
    let active: Bool
    let change: (NSUserActivity) -> Void
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let writer = modifier.value
        let node = inputs.node
        let prior = node.kept["activity"] as? PublishedActivity
        if writer.active {
            let published =
                prior?.activity.activityType == writer.type
                ? prior! : PublishedActivity(writer.type, writer.change)
            published.change = writer.change
            node.kept["activity"] = published
            node.updates.afterwards { [weak node, weak published] in
                guard let node, !node.isGone, let published,
                    node.kept["activity"] as? PublishedActivity === published
                else { return }
                node.reading { published.change(published.activity) }
                published.activity.needsSave = true
                if published !== prior { published.activity.becomeCurrent() }
            }
        } else {
            node.kept["activity"] = nil
        }
        return body(_Graph(), inputs)
    }
}

extension NSUserActivity {
    public enum TypedPayloadError: Error, Hashable {
        case encodingError
        case invalidContent
    }

    public func setTypedPayload<Payload: Codable>(_ payload: Payload) throws {
        guard let data = try? JSONEncoder().encode(payload) else { throw TypedPayloadError.encodingError }
        addUserInfoEntries(from: ["SwiftUI.typedPayload": data])
    }

    public func typedPayload<Payload: Codable>(_ type: Payload.Type) throws -> Payload {
        guard let data = userInfo?["SwiftUI.typedPayload"] as? Data,
            let payload = try? JSONDecoder().decode(type, from: data)
        else { throw TypedPayloadError.invalidContent }
        return payload
    }
}

private struct ExternalEvents {
    var preferred: Set<String> = []
    var allowed: Set<String> = []

    func accepts(_ value: String) -> Bool { return allowed.isEmpty || matches(allowed, value) }
    func prefers(_ value: String) -> Bool { return matches(preferred, value) }

    private func matches(_ choices: Set<String>, _ value: String) -> Bool {
        return choices.contains("*") || choices.contains(where: { value.range(of: $0) != nil })
    }
}

private struct ExternalEventsKey: EnvironmentKey {
    static let defaultValue = ExternalEvents()
}

struct SceneExternalEventsKey: EnvironmentKey {
    static let defaultValue: Set<String> = []
}

extension View {
    nonisolated public func handlesExternalEvents(
        preferring: Set<String>, allowing: Set<String>
    ) -> some View {
        return environment(
            \.[setting: SettingKind<ExternalEventsKey>()], ExternalEvents(preferred: preferring, allowed: allowing))
    }
}

extension Scene {
    nonisolated public func handlesExternalEvents(matching conditions: Set<String>) -> some Scene {
        return modifier(
            _EnvironmentKeyWritingModifier(
                keyPath: \.[setting: SettingKind<SceneExternalEventsKey>()], value: conditions))
    }
}

private struct BackgroundSessionEvent {
    let name: String
    let finished: () -> Void
}

public struct BackgroundTask<Request, Response>: Sendable {
    let request: @Sendable (String) -> Request?
    /// The name the system's task scheduler runs this work by, and what to hand the work then.
    var scheduled: (name: String, request: @Sendable () -> Request)? = nil
}

extension BackgroundTask {
    public static var urlSession: BackgroundTask<String, Void> { return BackgroundTask<String, Void>(request: { $0 }) }

    public static func urlSession(_ identifier: String) -> BackgroundTask<Void, Void> {
        return BackgroundTask<Void, Void>(request: { $0 == identifier ? () : nil })
    }

    public static func urlSession(matching: @escaping @Sendable (String) -> Bool) -> BackgroundTask<String, Void> {
        return BackgroundTask<String, Void>(request: { matching($0) ? $0 : nil })
    }
}

extension Scene {
    nonisolated public func backgroundTask<Request: Sendable, Response: Sendable>(
        _ task: BackgroundTask<Request, Response>, action: @escaping @Sendable (Request) async -> Response
    ) -> some Scene {
        return modifier(BackgroundSceneEvent(task: task, run: action))
    }
}

private nonisolated struct BackgroundSceneEvent<Request: Sendable, Response: Sendable>: _SceneModifier {
    let task: BackgroundTask<Request, Response>
    let run: @Sendable (Request) async -> Response
    typealias Body = Never

    static func _makeScene(
        modifier: _GraphValue<Self>, inputs: _SceneInputs, body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        let handler = modifier.value
        let receive: (BackgroundSessionEvent) -> Bool = { event in
            guard let request = handler.task.request(event.name) else { return false }
            Task { @MainActor in
                _ = await handler.run(request)
                event.finished()
            }
            return true
        }
        if let scheduled = handler.task.scheduled {
            keepScheduledTask(scheduled.name) { finished in
                Task { @MainActor in
                    _ = await handler.run(scheduled.request())
                    finished()
                }
            }
        }
        if let listener = inputs.node.kept["session"] as? EventListener<BackgroundSessionEvent> {
            listener.run = receive
        } else {
            inputs.node.kept["session"] = EventListener(sessionEvent, receive)
        }
        return body(_Graph(), inputs)
    }
}
