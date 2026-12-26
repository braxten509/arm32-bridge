// Shows windows declared by an app's scenes.
//
// Used by SwiftUI app entry points and document editors.
// Uses the running app, view storage, and bindings for window values.
//
// Main parts, in order: window groups, presented values, and window kinds.

import Foundation

nonisolated public struct WindowGroup<Content: View>: Scene {
    private let content: () -> Content
    private let id: String?
    private let title: Text?

    nonisolated public init(@ViewBuilder content: () -> Content) {
        self.init(id: nil, title: nil, lazyContent: onceMade(content))
    }

    nonisolated public init(id: String, @ViewBuilder content: () -> Content) {
        self.init(id: id, title: nil, lazyContent: onceMade(content))
    }

    @_disfavoredOverload
    nonisolated public init(_ title: Text, @ViewBuilder content: () -> Content) {
        self.init(id: nil, title: title, lazyContent: onceMade(content))
    }

    nonisolated public init(_ titleKey: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        self.init(Text(titleKey), content: content)
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(_ title: Title, @ViewBuilder content: () -> Content) {
        self.init(Text(title), content: content)
    }

    @_disfavoredOverload
    nonisolated public init(_ title: Text, id: String, @ViewBuilder content: () -> Content) {
        self.init(id: id, title: title, lazyContent: onceMade(content))
    }

    nonisolated public init(_ titleKey: LocalizedStringKey, id: String, @ViewBuilder content: () -> Content) {
        self.init(Text(titleKey), id: id, content: content)
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(_ title: Title, id: String, @ViewBuilder content: () -> Content) {
        self.init(Text(title), id: id, content: content)
    }

    @usableFromInline
    nonisolated internal init(
        id: String? = nil, title: Text? = nil, @ViewBuilder lazyContent: @escaping () -> Content
    ) {
        content = lazyContent
        self.id = id
        self.title = title
    }

    nonisolated public var body: some Scene {
        return SceneWindow(content: content, id: id, title: title)
    }

    nonisolated public static func _makeScene(scene: _GraphValue<Self>, inputs: _SceneInputs) -> _SceneOutputs {
        return SceneWindow<Content>._makeScene(
            scene: _GraphValue(SceneWindow(content: scene.value.content, id: scene.value.id, title: scene.value.title)),
            inputs: inputs)
    }
}

private func onceMade<Content>(_ make: () -> Content) -> () -> Content {
    let content = make()
    return { content }
}

private nonisolated struct SceneWindow<Content: View>: Scene {
    let content: () -> Content
    let id: String?
    let title: Text?
    typealias Body = Never

    nonisolated static func _makeScene(scene: _GraphValue<Self>, inputs: _SceneInputs) -> _SceneOutputs {
        onMain {
            let window = scene.value
            var inputs = inputs
            inputs.environment.savedSceneName = window.id
            let content = inputs.node.reading(window.content)
            let root = SceneRootContent(content: content)
            RunningApp.current?.show(root, inputs, title: window.title?._resolveText(in: inputs.environment))
        }
        return _SceneOutputs()
    }
}

private nonisolated struct SceneRootContent<Content: View>: View {
    let content: Content
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let made = make(view.value.content, 0, inputs)
        let transforms = inputs.environment[ScenePreferencesKey.self]
        return _ViewOutputs(
            entries: made.entries,
            preferences: { key in
                let values = made.preferences(key)
                return transforms[key]?(values) ?? values
            })
    }
}

nonisolated public struct PresentedWindowContent<Data: Codable & Hashable, Content: View>: View {
    let make: (Binding<Data?>) -> Content
    let defaultValue: (() -> Data)?
    public typealias Body = Never

    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let presented = view.value
        let value = inputs.node.kept["window value"] as? KeptValue<Data?> ?? KeptValue(presented.defaultValue?())
        inputs.node.kept["window value"] = value
        let binding = Binding(location: value, value: value.quietly)
        return SwiftUI.make(inputs.node.reading { presented.make(binding) }, 0, inputs)
    }
}

extension WindowGroup {
    nonisolated public init<Value: Codable & Hashable, Shown: View>(
        id: String, for type: Value.Type, @ViewBuilder content: @escaping (Binding<Value?>) -> Shown
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(id: id, lazyContent: { PresentedWindowContent(make: content, defaultValue: nil) })
    }

    nonisolated public init<Value: Codable & Hashable, Shown: View>(
        for type: Value.Type, @ViewBuilder content: @escaping (Binding<Value?>) -> Shown
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(lazyContent: { PresentedWindowContent(make: content, defaultValue: nil) })
    }

    nonisolated public init<Value: Codable & Hashable, Shown: View>(
        id: String, for type: Value.Type = Value.self, @ViewBuilder content: @escaping (Binding<Value>) -> Shown,
        defaultValue: @escaping () -> Value
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            id: id,
            lazyContent: {
                PresentedWindowContent(
                    make: { value in content(requiredWindowValue(value, defaultValue)) },
                    defaultValue: defaultValue)
            })
    }

    nonisolated public init<Value: Codable & Hashable, Shown: View>(
        for type: Value.Type = Value.self, @ViewBuilder content: @escaping (Binding<Value>) -> Shown,
        defaultValue: @escaping () -> Value
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(lazyContent: {
            PresentedWindowContent(
                make: { value in content(requiredWindowValue(value, defaultValue)) },
                defaultValue: defaultValue)
        })
    }
}

extension WindowGroup {
    @_disfavoredOverload
    nonisolated public init<Value: Codable & Hashable, Shown: View>(
        _ title: Text, for type: Value.Type,
        @ViewBuilder content: @escaping (Binding<Value?>) -> Shown
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            title: title,
            lazyContent: {
                PresentedWindowContent(
                    make: content,
                    defaultValue: nil)
            })
    }

    nonisolated public init<Value: Codable & Hashable, Shown: View>(
        _ titleKey: LocalizedStringKey, for type: Value.Type,
        @ViewBuilder content: @escaping (Binding<Value?>) -> Shown
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            title: Text(titleKey),
            lazyContent: {
                PresentedWindowContent(
                    make: content,
                    defaultValue: nil)
            })
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Value: Codable & Hashable, Shown: View>(
        _ title: Title, for type: Value.Type,
        @ViewBuilder content: @escaping (Binding<Value?>) -> Shown
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            title: Text(title),
            lazyContent: {
                PresentedWindowContent(
                    make: content,
                    defaultValue: nil)
            })
    }

    @_disfavoredOverload
    nonisolated public init<Value: Codable & Hashable, Shown: View>(
        _ title: Text, for type: Value.Type = Value.self,
        @ViewBuilder content: @escaping (Binding<Value>) -> Shown,
        defaultValue: @escaping () -> Value
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            title: title,
            lazyContent: {
                PresentedWindowContent(
                    make: { value in content(requiredWindowValue(value, defaultValue)) },
                    defaultValue: defaultValue)
            })
    }

    nonisolated public init<Value: Codable & Hashable, Shown: View>(
        _ titleKey: LocalizedStringKey, for type: Value.Type = Value.self,
        @ViewBuilder content: @escaping (Binding<Value>) -> Shown,
        defaultValue: @escaping () -> Value
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            title: Text(titleKey),
            lazyContent: {
                PresentedWindowContent(
                    make: { value in content(requiredWindowValue(value, defaultValue)) },
                    defaultValue: defaultValue)
            })
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Value: Codable & Hashable, Shown: View>(
        _ title: Title, for type: Value.Type = Value.self,
        @ViewBuilder content: @escaping (Binding<Value>) -> Shown,
        defaultValue: @escaping () -> Value
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            title: Text(title),
            lazyContent: {
                PresentedWindowContent(
                    make: { value in content(requiredWindowValue(value, defaultValue)) },
                    defaultValue: defaultValue)
            })
    }

    @_disfavoredOverload
    nonisolated public init<Value: Codable & Hashable, Shown: View>(
        _ title: Text, id: String, for type: Value.Type,
        @ViewBuilder content: @escaping (Binding<Value?>) -> Shown
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            id: id, title: title,
            lazyContent: {
                PresentedWindowContent(
                    make: content,
                    defaultValue: nil)
            })
    }

    nonisolated public init<Value: Codable & Hashable, Shown: View>(
        _ titleKey: LocalizedStringKey, id: String, for type: Value.Type,
        @ViewBuilder content: @escaping (Binding<Value?>) -> Shown
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            id: id, title: Text(titleKey),
            lazyContent: {
                PresentedWindowContent(
                    make: content,
                    defaultValue: nil)
            })
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Value: Codable & Hashable, Shown: View>(
        _ title: Title, id: String, for type: Value.Type,
        @ViewBuilder content: @escaping (Binding<Value?>) -> Shown
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            id: id, title: Text(title),
            lazyContent: {
                PresentedWindowContent(
                    make: content,
                    defaultValue: nil)
            })
    }

    @_disfavoredOverload
    nonisolated public init<Value: Codable & Hashable, Shown: View>(
        _ title: Text, id: String, for type: Value.Type = Value.self,
        @ViewBuilder content: @escaping (Binding<Value>) -> Shown,
        defaultValue: @escaping () -> Value
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            id: id, title: title,
            lazyContent: {
                PresentedWindowContent(
                    make: { value in content(requiredWindowValue(value, defaultValue)) },
                    defaultValue: defaultValue)
            })
    }

    nonisolated public init<Value: Codable & Hashable, Shown: View>(
        _ titleKey: LocalizedStringKey, id: String, for type: Value.Type = Value.self,
        @ViewBuilder content: @escaping (Binding<Value>) -> Shown,
        defaultValue: @escaping () -> Value
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            id: id, title: Text(titleKey),
            lazyContent: {
                PresentedWindowContent(
                    make: { value in content(requiredWindowValue(value, defaultValue)) },
                    defaultValue: defaultValue)
            })
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Value: Codable & Hashable, Shown: View>(
        _ title: Title, id: String, for type: Value.Type = Value.self,
        @ViewBuilder content: @escaping (Binding<Value>) -> Shown,
        defaultValue: @escaping () -> Value
    ) where Content == PresentedWindowContent<Value, Shown> {
        self.init(
            id: id, title: Text(title),
            lazyContent: {
                PresentedWindowContent(
                    make: { value in content(requiredWindowValue(value, defaultValue)) },
                    defaultValue: defaultValue)
            })
    }
}

private func requiredWindowValue<Value>(_ optional: Binding<Value?>, _ fallback: @escaping () -> Value)
    -> Binding<Value>
{
    return Binding(
        get: { optional.wrappedValue ?? fallback() },
        set: { value, transaction in
            optional.transaction(transaction).wrappedValue = value
        })
}

nonisolated public struct Window<Content: View>: Scene {
    private let group: WindowGroup<Content>

    nonisolated public init(_ titleKey: LocalizedStringKey, id: String, @ViewBuilder content: () -> Content) {
        group = WindowGroup(titleKey, id: id, content: content)
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(_ title: Title, id: String, @ViewBuilder content: () -> Content) {
        group = WindowGroup(title, id: id, content: content)
    }

    @_disfavoredOverload
    nonisolated public init(_ title: Text, id: String, @ViewBuilder content: () -> Content) {
        group = WindowGroup(title, id: id, content: content)
    }

    nonisolated public var body: some Scene { return group }
}

nonisolated public struct Settings<Content: View>: Scene {
    public let content: Content
    public typealias Body = Never

    nonisolated public init(@ViewBuilder content: () -> Content) { self.content = content() }

    nonisolated public static func _makeScene(scene: _GraphValue<Self>, inputs: _SceneInputs) -> _SceneOutputs {
        return _SceneOutputs()
    }
}
