// The settings around a view, which reach every view below the one that sets them.
//
// Used by `properties.swift` to give a view the ones it asks for, and by the modifiers that set them.
//
// Main parts, in order: keys, the settings themselves, and the ones games ask for by name.

import Combine
import Foundation
import UIKit

#if canImport(SafariServices)
    import SafariServices
#endif

public protocol EnvironmentKey {
    associatedtype Value
    static var defaultValue: Value { get }
    static func _valuesEqual(_ first: Value, _ second: Value) -> Bool
}

extension EnvironmentKey {
    public static func _valuesEqual(_ first: Value, _ second: Value) -> Bool { return isSame(first, second) }
}

extension EnvironmentKey where Value: Equatable {
    public static func _valuesEqual(_ first: Value, _ second: Value) -> Bool { return first == second }
}

/// Stands for a kind of model, to find the one that was set.
struct ModelKind<Model>: Hashable {}
/// The same for a setting: a path may not hold the type itself.
struct SettingKind<Key: EnvironmentKey>: Hashable {}

public struct EnvironmentValues: CustomStringConvertible {
    private static var lastStamp = 0

    private var values: [ObjectIdentifier: Any] = [:]
    /// Two sets of settings with the same number are the same.
    private(set) var stamp = 0

    public init() {}

    public var description: String { return "\(values.count) settings" }

    public subscript<Key: EnvironmentKey>(key: Key.Type) -> Key.Value {
        get { return (values[ObjectIdentifier(key)] as? Kept<Key.Value>)?.value ?? Key.defaultValue }
        set { set(ObjectIdentifier(key), Kept(value: newValue)) }
    }

    subscript<Key: EnvironmentKey>(setting kind: SettingKind<Key>) -> Key.Value {
        get { return self[Key.self] }
        set { self[Key.self] = newValue }
    }
    subscript<Model: AnyObject>(model kind: ModelKind<Model>) -> Model? {
        get { return values[ObjectIdentifier(Model.self)] as? Model }
        set { set(ObjectIdentifier(Model.self), newValue) }
    }

    subscript<Model: AnyObject>(needed kind: ModelKind<Model>) -> Model {
        guard let model = self[model: kind] else { fatalError("No Observable object of type \(Model.self) found.") }
        return model
    }

    private mutating func set(_ key: ObjectIdentifier, _ value: Any?) {
        values[key] = value
        EnvironmentValues.lastStamp += 1
        stamp = EnvironmentValues.lastStamp
    }
}

/// How far the app is in front.
public enum ScenePhase: Comparable {
    case background
    case inactive
    case active
}

public enum ColorScheme: CaseIterable {
    case light
    case dark
}

public enum UserInterfaceSizeClass {
    case compact
    case regular
}

@frozen
public enum Visibility: Hashable, CaseIterable {
    case automatic
    case visible
    case hidden
}

public enum LayoutDirection: Hashable, CaseIterable {
    case leftToRight
    case rightToLeft
}

private struct ScenePhaseKey: EnvironmentKey { static let defaultValue = ScenePhase.background }
private struct ColorSchemeKey: EnvironmentKey { static let defaultValue = ColorScheme.light }
private struct EnabledKey: EnvironmentKey { static let defaultValue = true }
private struct ScaleKey: EnvironmentKey { static var defaultValue: CGFloat { return UIScreen.main.scale } }
private struct HorizontalClassKey: EnvironmentKey { static let defaultValue: UserInterfaceSizeClass? = .compact }
private struct VerticalClassKey: EnvironmentKey {
    static var defaultValue: UserInterfaceSizeClass? {
        let size = UIScreen.main.bounds.size
        return size.width > size.height ? .compact : .regular
    }
}
private struct DirectionKey: EnvironmentKey { static let defaultValue = LayoutDirection.leftToRight }
private struct LocaleKey: EnvironmentKey { static var defaultValue: Locale { return .autoupdatingCurrent } }
private struct CalendarKey: EnvironmentKey { static var defaultValue: Calendar { return .autoupdatingCurrent } }
private struct TimeZoneKey: EnvironmentKey { static var defaultValue: TimeZone { return .autoupdatingCurrent } }
private struct OpenKey: EnvironmentKey { static var defaultValue: OpenURLAction { return OpenURLAction(handler: nil) } }
private struct DismissKey: EnvironmentKey { static let defaultValue = DismissAction(leave: nil) }

extension EnvironmentValues {
    public var scenePhase: ScenePhase {
        get { return self[ScenePhaseKey.self] }
        set { self[ScenePhaseKey.self] = newValue }
    }
    public var colorScheme: ColorScheme {
        get { return self[ColorSchemeKey.self] }
        set { self[ColorSchemeKey.self] = newValue }
    }
    public var isEnabled: Bool {
        get { return self[EnabledKey.self] }
        set { self[EnabledKey.self] = newValue }
    }
    public var displayScale: CGFloat {
        get { return self[ScaleKey.self] }
        set { self[ScaleKey.self] = newValue }
    }
    public var pixelLength: CGFloat { return 1 / displayScale }
    public var horizontalSizeClass: UserInterfaceSizeClass? {
        get { return self[HorizontalClassKey.self] }
        set { self[HorizontalClassKey.self] = newValue }
    }
    public var verticalSizeClass: UserInterfaceSizeClass? {
        get { return self[VerticalClassKey.self] }
        set { self[VerticalClassKey.self] = newValue }
    }
    public var layoutDirection: LayoutDirection {
        get { return self[DirectionKey.self] }
        set { self[DirectionKey.self] = newValue }
    }
    public var locale: Locale {
        get { return self[LocaleKey.self] }
        set { self[LocaleKey.self] = newValue }
    }
    public var calendar: Calendar {
        get { return self[CalendarKey.self] }
        set { self[CalendarKey.self] = newValue }
    }
    public var timeZone: TimeZone {
        get { return self[TimeZoneKey.self] }
        set { self[TimeZoneKey.self] = newValue }
    }
    public var accessibilityReduceMotion: Bool { return UIAccessibility.isReduceMotionEnabled }
    @preconcurrency
    @MainActor
    public var openURL: OpenURLAction {
        get { return self[OpenKey.self] }
        set { self[OpenKey.self] = newValue }
    }
    @preconcurrency
    @MainActor
    public var dismiss: DismissAction { return self[DismissKey.self] }

    /// What `dismiss` does in a screen shown on top of another.
    mutating func setLeave(_ leave: @escaping () -> Void) { self[DismissKey.self] = DismissAction(leave: leave) }
}

/// Opens a web address, in the program's own way if it set one.
@preconcurrency
@MainActor
public struct OpenURLAction {
    public struct Result {
        fileprivate enum Kind {
            case handled
            case discarded
            case system(URL?, Bool?)
        }
        fileprivate let kind: Kind

        public static let handled = Result(kind: .handled)
        public static let discarded = Result(kind: .discarded)
        public static let systemAction = Result(kind: .system(nil, nil))
        public static func systemAction(_ url: URL) -> Result { return Result(kind: .system(url, nil)) }

        public static func systemAction(_ url: URL? = nil, prefersInApp: Bool) -> Result {
            return Result(kind: .system(url, prefersInApp))
        }
    }

    private let handler: ((URL) -> Result)?
    var prefersInApp = false

    nonisolated init(handler: ((URL) -> Result)?) { self.handler = handler }

    public init(handler: @escaping (URL) -> Result) { self.handler = handler }

    public func callAsFunction(_ url: URL) { callAsFunction(url) { _ in } }

    public func callAsFunction(_ url: URL, completion: @escaping (_ accepted: Bool) -> Void) {
        open(url, prefersInApp: prefersInApp, completion: completion)
    }

    public func callAsFunction(_ url: URL, prefersInApp: Bool) {
        open(url, prefersInApp: prefersInApp) { _ in }
    }

    private func open(_ url: URL, prefersInApp: Bool, completion: @escaping (Bool) -> Void) {
        switch (handler?(url) ?? .systemAction).kind {
        case .handled: completion(true)
        case .discarded: completion(false)
        case let .system(other, preference):
            let target = other ?? url
            #if canImport(SafariServices)
                if preference ?? prefersInApp, let scheme = target.scheme?.lowercased(),
                    scheme == "http" || scheme == "https",
                    NSClassFromString("SFSafariViewController") != nil,
                    let presenter = RunningApp.current?.presenter
                {
                    presenter.present(SFSafariViewController(url: target), animated: true) { completion(true) }
                    return
                }
            #endif
            UIApplication.shared.open(target, options: [:]) { completion($0) }
        }
    }
}

/// Closes the screen a view is in, where that is one shown on top of another.
@preconcurrency
@MainActor
public struct DismissAction {
    private let leave: (() -> Void)?

    nonisolated init(leave: (() -> Void)?) { self.leave = leave }

    public func callAsFunction() { leave?() }
}
