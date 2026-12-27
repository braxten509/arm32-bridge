// Holds scene settings for windows and the phone's own window controls.
//
// Used by app scenes and by views that read window settings.
// Uses UIKit and the environment and preference modifiers.
//
// Main parts, in order: window settings, scene modifiers, and erased scenes.

import Darwin
import UIKit

public struct ToolbarLabelStyle: Sendable, Equatable {
    let storageValue: Int
    public static var automatic: Self { return Self(storageValue: 0) }
    public static var titleAndIcon: Self { return Self(storageValue: 1) }
    public static var iconOnly: Self { return Self(storageValue: 2) }
    public static var titleOnly: Self { return Self(storageValue: 3) }
}

public struct SceneRestorationBehavior: Sendable {
    let restores: Bool
    public static let automatic = Self(restores: true)
    public static let disabled = Self(restores: false)
}

public struct WindowManagerRole: Sendable {
    private let kind: Int
    public static let automatic = Self(kind: 0)
    public static let principal = Self(kind: 1)
    public static let associated = Self(kind: 2)
}

public struct WindowToolbarFullScreenVisibility: Sendable {
    private let kind: Int
    public static let automatic = Self(kind: 0)
    public static let visible = Self(kind: 1)
    public static let onHover = Self(kind: 2)
}

private struct ToolbarStyleKey: EnvironmentKey {
    static let defaultValue: ToolbarLabelStyle? = nil
}

private struct SceneRestorationKey: EnvironmentKey {
    static let defaultValue = SceneRestorationBehavior.automatic
}

private let assistiveAccessIsActive: Bool = {
    guard let libraries = dlopen(nil, RTLD_LAZY) else { return false }
    defer { dlclose(libraries) }
    guard let symbol = dlsym(libraries, "AXAssistiveAccessEnabled") else { return false }
    return unsafeBitCast(symbol, to: (@convention(c) () -> Int8).self)() != 0
}()

extension EnvironmentValues {
    public var supportsMultipleWindows: Bool { return onMain { UIApplication.shared.supportsMultipleScenes } }
    public var accessibilityAssistiveAccessEnabled: Bool { return assistiveAccessIsActive }

    public var toolbarLabelStyle: ToolbarLabelStyle? {
        get { return self[ToolbarStyleKey.self] }
        set { self[ToolbarStyleKey.self] = newValue }
    }

    var sceneRestoration: SceneRestorationBehavior {
        get { return self[SceneRestorationKey.self] }
        set { self[SceneRestorationKey.self] = newValue }
    }
}

extension _EnvironmentKeyTransformModifier: _SceneModifier {
    public static func _makeScene(
        modifier: _GraphValue<Self>, inputs: _SceneInputs,
        body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        var inputs = inputs
        let change = modifier.value
        change.transform(&inputs.environment[keyPath: change.keyPath])
        return body(_Graph(), inputs)
    }
}

extension View {
    nonisolated public func transformEnvironment<Value>(
        _ keyPath: WritableKeyPath<EnvironmentValues, Value>, transform: @escaping (inout Value) -> Void
    ) -> some View { return modifier(_EnvironmentKeyTransformModifier(keyPath: keyPath, transform: transform)) }
}

extension Scene {
    nonisolated public func transformEnvironment<Value>(
        _ keyPath: WritableKeyPath<EnvironmentValues, Value>, transform: @escaping (inout Value) -> Void
    ) -> some Scene { return modifier(_EnvironmentKeyTransformModifier(keyPath: keyPath, transform: transform)) }

    nonisolated public func restorationBehavior(_ behavior: SceneRestorationBehavior) -> some Scene {
        return modifier(_EnvironmentKeyWritingModifier(keyPath: \.sceneRestoration, value: behavior))
    }

    nonisolated public func windowManagerRole(_ role: WindowManagerRole) -> some Scene { return self }

    nonisolated public func windowToolbarLabelStyle(fixed: ToolbarLabelStyle) -> some Scene { return self }

    nonisolated public func windowToolbarLabelStyle(_ toolbarLabelStyle: Binding<ToolbarLabelStyle>) -> some Scene {
        return self
    }

    nonisolated public func preference<Key: PreferenceKey>(key: Key.Type = Key.self, value: Key.Value) -> some Scene {
        return modifier(ScenePreference<Key>(transform: { _ in value }))
    }

    nonisolated public func transformPreference<Key: PreferenceKey>(
        _ key: Key.Type = Key.self, _ callback: @escaping (inout Key.Value) -> Void
    ) -> some Scene {
        return modifier(
            ScenePreference<Key>(transform: { value in
                var value = value
                callback(&value)
                return value
            }))
    }
}

nonisolated struct ScenePreference<Key: PreferenceKey>: _SceneModifier {
    let transform: (Key.Value) -> Key.Value
    typealias Body = Never

    static func _makeScene(
        modifier: _GraphValue<Self>, inputs: _SceneInputs,
        body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        var inputs = inputs
        var modifiers = inputs.environment[ScenePreferencesKey.self]
        let key = ObjectIdentifier(Key.self)
        let prior = modifiers[key]
        let transform = modifier.value.transform
        modifiers[key] = { values in
            let transformed: [Any] = [Kept(value: transform(Key.whole(values)))]
            return prior?(transformed) ?? transformed
        }
        inputs.environment[ScenePreferencesKey.self] = modifiers
        return body(_Graph(), inputs)
    }
}

extension _PreferenceTransformModifier: _SceneModifier {
    public static func _makeScene(
        modifier: _GraphValue<Self>, inputs: _SceneInputs,
        body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        let preference = ScenePreference<Key> { value in
            var changed = value
            modifier.value.transform(&changed)
            return changed
        }
        return ScenePreference<Key>._makeScene(modifier: _GraphValue(preference), inputs: inputs, body: body)
    }
}

struct ScenePreferencesKey: EnvironmentKey {
    static let defaultValue: [ObjectIdentifier: ([Any]) -> [Any]] = [:]
}

@usableFromInline
internal class LimitedAvailabilitySceneStorageBase {
    let make: (_SceneInputs) -> _SceneOutputs

    init<Content: Scene>(_ content: Content) {
        make = { Content._makeScene(scene: _GraphValue(content), inputs: $0) }
    }

}

@frozen @usableFromInline @MainActor @preconcurrency
internal struct LimitedAvailabilityScene: Scene {
    @usableFromInline
    internal var storage: LimitedAvailabilitySceneStorageBase
    @usableFromInline
    internal typealias Body = Never

    @usableFromInline
    internal init<Content: Scene>(_ scene: Content) { storage = LimitedAvailabilitySceneStorageBase(scene) }

    @usableFromInline
    internal var body: Never { fatalError("An erased scene has no body") }

    @usableFromInline
    nonisolated internal static func _makeScene(scene: _GraphValue<Self>, inputs: _SceneInputs) -> _SceneOutputs {
        return onMain { scene.value.storage.make(inputs) }
    }
}

extension SceneBuilder {
    public static func buildLimitedAvailability<Content: Scene>(_ content: Content) -> some Scene {
        return onMain { LimitedAvailabilityScene(content) }
    }
}

nonisolated public struct AssistiveAccess<Content: View>: Scene {
    private let content: Content

    nonisolated public init(@ViewBuilder content: () -> Content) { self.content = content() }

    nonisolated public var body: some Scene { return WindowGroup { content } }

    nonisolated public static func _makeScene(scene: _GraphValue<Self>, inputs: _SceneInputs) -> _SceneOutputs {
        guard inputs.environment.accessibilityAssistiveAccessEnabled else { return _SceneOutputs() }
        return onMain {
            WindowGroup<Content>._makeScene(
                scene: _GraphValue(WindowGroup { scene.value.content }),
                inputs: inputs)
        }
    }
}
