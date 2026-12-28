// What an app asks about its widgets and controls: which the person placed, and to make them anew.
//
// Used by apps after their data changes.
// Uses the C call `gamebridge_widgets_listen`, by which the side that shows widgets is told of reload requests.
//
// Main parts, in order: the reload listener, widget information, the center, and controls.
//
// No widget is on the home screen until the phone side places one and says so through
// `gamebridge_widgets_placed(json)`: a list of objects with `kind` and `family` (the family's number).

import AppIntents
import Foundation
import Intents

typealias ReloadListener = @convention(c) (UnsafePointer<CChar>) -> Void

/// A placed widget as the phone side reports it.
struct PlacedWidget: Codable {
    var kind: String
    var family: Int
}

/// What the app and the side that shows its widgets tell each other.
final class WidgetBoard: @unchecked Sendable {
    static let shared = WidgetBoard()

    private let lock = NSLock()
    private var listener: ReloadListener?
    private var placed: [PlacedWidget] = []

    var widgets: [PlacedWidget] {
        lock.lock()
        defer { lock.unlock() }
        return placed
    }

    func place(_ widgets: [PlacedWidget]) {
        lock.lock()
        placed = widgets
        lock.unlock()
    }

    func listen(_ new: ReloadListener?) {
        lock.lock()
        listener = new
        lock.unlock()
    }

    /// Tells the showing side that widgets of `kind` should be made anew; an empty kind means all.
    func reload(_ kind: String) {
        lock.lock()
        let current = listener
        lock.unlock()
        kind.withCString { current?($0) }
    }
}

@_cdecl("gamebridge_widgets_listen")
public func gamebridgeWidgetsListen(_ listener: (@convention(c) (UnsafePointer<CChar>) -> Void)?) {
    WidgetBoard.shared.listen(listener)
}

@_cdecl("gamebridge_widgets_placed")
public func gamebridgeWidgetsPlaced(_ json: UnsafePointer<CChar>) {
    let data = Data(String(cString: json).utf8)
    WidgetBoard.shared.place((try? JSONDecoder().decode([PlacedWidget].self, from: data)) ?? [])
}

public struct WidgetInfo: @unchecked Sendable {
    public let configuration: INIntent?
    public let family: WidgetFamily
    public let kind: String

    init(kind: String, family: WidgetFamily) {
        configuration = nil
        self.family = family
        self.kind = kind
    }

    public func widgetConfigurationIntent<Intent: WidgetConfigurationIntent>(
        of intentType: Intent.Type = Intent.self
    ) -> Intent? {
        nil
    }
}

extension WidgetInfo: Identifiable, Hashable, Equatable {
    public typealias ID = WidgetInfo

    public var id: WidgetInfo { self }

    public static func == (a: WidgetInfo, b: WidgetInfo) -> Bool { a.kind == b.kind && a.family == b.family }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(kind)
        hasher.combine(family)
    }
}

extension WidgetInfo: CustomDebugStringConvertible {
    public var debugDescription: String { "WidgetInfo(kind: \(kind), family: \(family))" }
}

public struct WidgetPushInfo: Sendable {
    public let token: Data
}

public protocol WidgetPushHandler {
    init()
    func pushTokenDidChange(_ pushInfo: WidgetPushInfo, widgets: [WidgetInfo])
}

public class WidgetCenter {
    public static let shared = WidgetCenter()

    public struct UserInfoKey {
        public static let kind = "WGWidgetUserInfoKeyKind"
        public static let family = "WGWidgetUserInfoKeyFamily"
        public static let activityID = "WGWidgetUserInfoKeyActivityID"
    }

    private init() {}

    private var current: [WidgetInfo] {
        WidgetBoard.shared.widgets.compactMap { placed in
            WidgetFamily(rawValue: placed.family).map { WidgetInfo(kind: placed.kind, family: $0) }
        }
    }

    public func invalidateConfigurationRecommendations() {}

    @preconcurrency public func getCurrentConfigurations(
        _ completion: @escaping @Sendable (Result<[WidgetInfo], any Error>) -> Void
    ) {
        let widgets = current
        DispatchQueue.global().async { completion(.success(widgets)) }
    }

    public func currentConfigurations() async throws -> [WidgetInfo] { current }

    public func reloadTimelines(ofKind kind: String) { WidgetBoard.shared.reload(kind) }

    public func reloadAllTimelines() { WidgetBoard.shared.reload("") }

}

// In extensions, as Apple's are: apps call these directly, not through the class.
extension WidgetCenter {
    public func invalidateRelevance(ofKind kind: String) {}
}

extension WidgetCenter {
    public var currentPushInfo: WidgetPushInfo? {
        get async { nil }
    }
}

public struct ControlPushInfo {
    public let token: Data
}

public struct ControlInfo {
    public func configurationIntent<Intent: ControlConfigurationIntent>(
        of intentType: Intent.Type = Intent.self
    ) -> Intent? {
        nil
    }

    public let kind: String
    public var pushInfo: ControlPushInfo?
}

extension ControlInfo: Identifiable, Hashable, Equatable {
    public typealias ID = String

    public var id: String { kind }

    public static func == (lhs: ControlInfo, rhs: ControlInfo) -> Bool { lhs.kind == rhs.kind }

    public func hash(into hasher: inout Hasher) { hasher.combine(kind) }
}

public protocol ControlPushHandler {
    init()
    func pushTokensDidChange(controls: [ControlInfo])
}

/// The controls in Control Center, of which there are none until this phone's side places one.
public class ControlCenter {
    public static let shared = ControlCenter()

    private init() {}

    public func currentControls() async throws -> [ControlInfo] { [] }

    public func reloadControls(ofKind kind: String) { WidgetBoard.shared.reload(kind) }

    public func reloadAllControls() { WidgetBoard.shared.reload("") }
}
