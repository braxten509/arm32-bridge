// Carries window settings and asks UIKit to activate windows.
//
// Used by scene declarations and views with an open window action.
// Uses the scene environment and UIKit scene activation.
//
// Main parts, in order: window settings, window style, and activation.

import UIKit

public struct WindowResizability: Sendable {
    private let kind: Int
    nonisolated(unsafe) public static var automatic = Self(kind: 0)
    nonisolated(unsafe) public static var contentMinSize = Self(kind: 1)
    nonisolated(unsafe) public static var contentSize = Self(kind: 2)
}

private struct WindowSizeSetting: EnvironmentKey { static let defaultValue: CGSize? = nil }
private struct WindowResizabilitySetting: EnvironmentKey {
    static let defaultValue = WindowResizability.automatic
}

extension Scene {
    nonisolated public func defaultSize(_ size: CGSize) -> some Scene {
        return modifier(_EnvironmentKeyWritingModifier(
            keyPath: \.[setting: SettingKind<WindowSizeSetting>()], value: size))
    }

    nonisolated public func defaultSize(width: CGFloat, height: CGFloat) -> some Scene {
        return defaultSize(CGSize(width: width, height: height))
    }

    nonisolated public func windowResizability(_ resizability: WindowResizability) -> some Scene {
        return modifier(_EnvironmentKeyWritingModifier(
            keyPath: \.[setting: SettingKind<WindowResizabilitySetting>()], value: resizability))
    }
}

public struct WindowBackgroundShapeStyle: ShapeStyle {
    public typealias Resolved = Never
    public init() {}
    public func _apply(to shape: inout _ShapeStyle_Shape) { BackgroundStyle()._apply(to: &shape) }
    public static func _apply(to type: inout _ShapeStyle_ShapeType) { BackgroundStyle._apply(to: &type) }
}

@MainActor @preconcurrency
public struct OpenWindowAction {
    public func callAsFunction(id: String) { activate(id: id, type: nil, value: nil) }

    public func callAsFunction<D: Codable & Hashable>(value: D) {
        activate(id: nil, type: String(reflecting: D.self), value: try? JSONEncoder().encode(value))
    }

    public func callAsFunction<D: Codable & Hashable>(id: String, value: D) {
        activate(id: id, type: String(reflecting: D.self), value: try? JSONEncoder().encode(value))
    }

    private func activate(id: String?, type: String?, value: Data?) {
        let application = UIApplication.shared
        guard application.supportsMultipleScenes else { return }
        let activity = windowActivity(id: id, type: type, value: value)
        application.requestSceneSessionActivation(nil, userActivity: activity, options: nil, errorHandler: nil)
    }
}

/// What a request for a window carries: its group's name and the value it is to show.
private func windowActivity(id: String?, type: String?, value: Data?) -> NSUserActivity {
    let activity = NSUserActivity(activityType: "SwiftUI.OpenWindow")
    var info: [AnyHashable: Any] = [:]
    if let id { info["id"] = id }
    if let type { info["type"] = type }
    if let value { info["value"] = value }
    activity.userInfo = info
    return activity
}

/// Requests for a window of a scene delegate that hosts SwiftUI scenes.
extension UISceneSessionActivationRequest {
    public init?<D: UIHostingSceneDelegate>(hostingDelegateClass: D.Type) {
        self.init(userActivity: windowActivity(id: nil, type: nil, value: nil))
    }

    public init?<D: UIHostingSceneDelegate>(hostingDelegateClass: D.Type, id: String) {
        self.init(userActivity: windowActivity(id: id, type: nil, value: nil))
    }

    public init?<H: UIHostingSceneDelegate, D: Codable & Hashable>(hostingDelegateClass: H.Type, value: D) {
        guard let coded = try? JSONEncoder().encode(value) else { return nil }
        self.init(userActivity: windowActivity(id: nil, type: String(reflecting: D.self), value: coded))
    }

    public init?<H: UIHostingSceneDelegate, D: Codable & Hashable>(
        hostingDelegateClass: H.Type, id: String, value: D
    ) {
        guard let coded = try? JSONEncoder().encode(value) else { return nil }
        self.init(userActivity: windowActivity(id: id, type: String(reflecting: D.self), value: coded))
    }
}

extension EnvironmentValues {
    public var openWindow: OpenWindowAction { return onMain { OpenWindowAction() } }
    public var supportsRemoteScenes: Bool { return false }
    public var isSceneCaptured: Bool {
        get { return self[SceneCaptureSetting.self] ?? onMain { UIScreen.main.isCaptured } }
        set { self[SceneCaptureSetting.self] = newValue }
    }
}

private struct WindowActivationEventsSetting: EnvironmentKey { static let defaultValue: Bool? = nil }
private struct SceneCaptureSetting: EnvironmentKey { static let defaultValue: Bool? = nil }

extension View {
    nonisolated public func allowsWindowActivationEvents(_ value: Bool?) -> some View {
        return environment(\.[setting: SettingKind<WindowActivationEventsSetting>()], value)
    }

    nonisolated public func staticAllowsWindowActivationEvents() -> some View {
        return allowsWindowActivationEvents(true)
    }
}
