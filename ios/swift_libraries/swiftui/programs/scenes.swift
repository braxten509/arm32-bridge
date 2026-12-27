// The start of a SwiftUI program: its app, the scenes that make it up, and the window.
//
// Used by programs whose entry is a SwiftUI `App`. Uses UIKit's application and window, and
// `UIHostingController` for the first screen.
//
// Main parts, in order: `App` and `Scene`, `SceneBuilder`, modifiers of scenes, `WindowGroup`,
// the program's own app delegate, and `RunningApp`, which holds it all.

import Combine
import Foundation
import Observation
import UIKit

@preconcurrency
@MainActor
public protocol App {
    associatedtype Body: Scene
    @SceneBuilder
    var body: Body { get }
    init()
}

extension App {
    public static func main() { RunningApp.start(Self()) }
}

@preconcurrency
@MainActor
public protocol Scene {
    associatedtype Body: Scene
    @SceneBuilder
    var body: Body { get }
    nonisolated static func _makeScene(scene: _GraphValue<Self>, inputs: _SceneInputs) -> _SceneOutputs
}

extension Scene {
    nonisolated public static func _makeScene(scene: _GraphValue<Self>, inputs: _SceneInputs) -> _SceneOutputs {
        return onMain {
            let node = inputs.node
            node.again = { [unowned node] environment in
                node.isStale = false
                node.environment = environment
                var connected = scene.value
                connectProperties(of: &connected, to: node)
                make(node.reading { connected.body }, 0, _SceneInputs(node: node, environment: environment))
            }
            node.again?(inputs.environment)
            return _SceneOutputs()
        }
    }
}

/// Makes `scene` at place `key` below `inputs`. Scenes are few, so none is ever skipped.
private func make<Content: Scene>(_ scene: Content, _ key: AnyHashable, _ inputs: _SceneInputs) {
    let node = inputs.node.child(key, Content.self)
    _ = Content._makeScene(
        scene: _GraphValue(scene), inputs: _SceneInputs(node: node, environment: inputs.environment))
}

extension Scene where Body == Never {
    public var body: Never { fatalError("\(Self.self) has no body") }
}

extension Never: Scene {}

@resultBuilder
public struct SceneBuilder {
    public static func buildBlock() -> some Scene { return _EmptyScene() }
    public static func buildBlock<Content: Scene>(_ content: Content) -> Content { return content }
    public static func buildBlock<Part0: Scene, Part1: Scene>(
        _ part0: Part0, _ part1: Part1
    ) -> some Scene { return _TupleScene((part0, part1)) }
    public static func buildBlock<Part0: Scene, Part1: Scene, Part2: Scene>(
        _ part0: Part0, _ part1: Part1, _ part2: Part2
    ) -> some Scene { return _TupleScene((part0, part1, part2)) }
    public static func buildBlock<Part0: Scene, Part1: Scene, Part2: Scene, Part3: Scene>(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3
    ) -> some Scene { return _TupleScene((part0, part1, part2, part3)) }
    public static func buildBlock<Part0: Scene, Part1: Scene, Part2: Scene, Part3: Scene, Part4: Scene>(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4
    ) -> some Scene { return _TupleScene((part0, part1, part2, part3, part4)) }
    public static func buildBlock<Part0: Scene, Part1: Scene, Part2: Scene, Part3: Scene, Part4: Scene, Part5: Scene>(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5
    ) -> some Scene { return _TupleScene((part0, part1, part2, part3, part4, part5)) }
    public static func buildBlock<
        Part0: Scene, Part1: Scene, Part2: Scene, Part3: Scene, Part4: Scene, Part5: Scene, Part6: Scene
    >(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5, _ part6: Part6
    ) -> some Scene { return _TupleScene((part0, part1, part2, part3, part4, part5, part6)) }
    public static func buildBlock<
        Part0: Scene, Part1: Scene, Part2: Scene, Part3: Scene, Part4: Scene, Part5: Scene, Part6: Scene, Part7: Scene
    >(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5, _ part6: Part6,
        _ part7: Part7
    ) -> some Scene { return _TupleScene((part0, part1, part2, part3, part4, part5, part6, part7)) }
    public static func buildBlock<
        Part0: Scene, Part1: Scene, Part2: Scene, Part3: Scene, Part4: Scene, Part5: Scene, Part6: Scene, Part7: Scene,
        Part8: Scene
    >(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5, _ part6: Part6,
        _ part7: Part7, _ part8: Part8
    ) -> some Scene { return _TupleScene((part0, part1, part2, part3, part4, part5, part6, part7, part8)) }
    public static func buildBlock<
        Part0: Scene, Part1: Scene, Part2: Scene, Part3: Scene, Part4: Scene, Part5: Scene, Part6: Scene, Part7: Scene,
        Part8: Scene, Part9: Scene
    >(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5, _ part6: Part6,
        _ part7: Part7, _ part8: Part8, _ part9: Part9
    ) -> some Scene { return _TupleScene((part0, part1, part2, part3, part4, part5, part6, part7, part8, part9)) }
}

public struct _EmptyScene: Scene {
    public typealias Body = Never
    @usableFromInline nonisolated init() {}
    nonisolated public static func _makeScene(
        scene: _GraphValue<_EmptyScene>, inputs: _SceneInputs
    ) -> _SceneOutputs { return _SceneOutputs() }
}

@frozen
public struct _TupleScene<Scenes>: Scene {
    public var value: Scenes
    public typealias Body = Never
    nonisolated public var body: Never { return fatalError("A scene tuple has no body") }
    @inlinable
    nonisolated public init(_ value: Scenes) { self.value = value }

    nonisolated public static func _makeScene(
        scene: _GraphValue<_TupleScene<Scenes>>, inputs: _SceneInputs
    ) -> _SceneOutputs {
        var value = scene.value.value
        withUnsafePointer(to: &value) { tuple in
            for (index, field) in fields(of: Scenes.self).enumerated() {
                guard let kind = field.type as? any Scene.Type else { continue }
                make(kind, at: UnsafeRawPointer(tuple) + field.offset, index, inputs)
            }
        }
        return _SceneOutputs()
    }

    nonisolated private static func make<Content: Scene>(
        _ kind: Content.Type, at address: UnsafeRawPointer, _ index: Int, _ inputs: _SceneInputs
    ) {
        SwiftUI.make(address.assumingMemoryBound(to: Content.self).pointee, index, inputs)
    }
}

public protocol _SceneModifier {
    associatedtype Body: Scene
    @SceneBuilder
    func body(content: SceneContent) -> Body
    typealias SceneContent = _SceneModifier_Content<Self>
    static func _makeScene(
        modifier: _GraphValue<Self>, inputs: _SceneInputs, body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs
}

extension _SceneModifier {
    public static func _makeScene(
        modifier: _GraphValue<Self>, inputs: _SceneInputs, body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        make(modifier.value.body(content: _SceneModifier_Content(made: body)), 1, inputs)
        return _SceneOutputs()
    }
}

extension _SceneModifier {
    public func concat<Modifier>(_ modifier: Modifier) -> ModifiedContent<Self, Modifier> {
        return ModifiedContent(content: self, modifier: modifier)
    }
}

extension ModifiedContent: _SceneModifier where Content: _SceneModifier, Modifier: _SceneModifier {
    public static func _makeScene(
        modifier: _GraphValue<Self>, inputs: _SceneInputs, body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        let pair = modifier.value
        return Modifier._makeScene(modifier: _GraphValue(pair.modifier), inputs: inputs) { _, updated in
            let node = updated.node.child("inner scene modifier", Content.self)
            return node.remaking {
                Content._makeScene(modifier: _GraphValue(pair.content),
                                   inputs: _SceneInputs(node: node, environment: updated.environment), body: body)
            }
        }
    }
}

extension _SceneModifier where Body == Never {
    public func body(content: SceneContent) -> Never { fatalError("\(Self.self) has no body") }
}

nonisolated public struct _SceneModifier_Content<Modifier: _SceneModifier>: Scene {
    let made: (_Graph, _SceneInputs) -> _SceneOutputs
    public typealias Body = Never
    public static func _makeScene(
        scene: _GraphValue<_SceneModifier_Content<Modifier>>, inputs: _SceneInputs
    ) -> _SceneOutputs { return scene.value.made(_Graph(), inputs) }
}

extension ModifiedContent: Scene where Content: Scene, Modifier: _SceneModifier {
    nonisolated public var body: Never { return fatalError("A modified scene has no body") }

    nonisolated public static func _makeScene(
        scene: _GraphValue<ModifiedContent<Content, Modifier>>, inputs: _SceneInputs
    ) -> _SceneOutputs {
        let content = scene.value.content
        return Modifier._makeScene(modifier: _GraphValue(scene.value.modifier), inputs: inputs) { _, inputs in
            make(content, 0, inputs)
            return _SceneOutputs()
        }
    }
}

extension _EnvironmentKeyWritingModifier: _SceneModifier {
    public static func _makeScene(
        modifier: _GraphValue<_EnvironmentKeyWritingModifier<Value>>, inputs: _SceneInputs,
        body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        var inputs = inputs
        inputs.environment[keyPath: modifier.value.keyPath] = modifier.value.value
        return body(_Graph(), inputs)
    }
}

extension Scene {
    @inlinable
    nonisolated public func modifier<Modifier>(_ modifier: Modifier) -> ModifiedContent<Self, Modifier> {
        return .init(content: self, modifier: modifier)
    }
    @inlinable
    nonisolated public func onChange<Value: Equatable>(
        of value: Value, perform action: @escaping (_ newValue: Value) -> Void
    ) -> some Scene { return modifier(_ValueActionModifier(value: value, action: action)) }
    nonisolated public func onChange<Value: Equatable>(
        of value: Value, initial: Bool = false, _ action: @escaping (_ oldValue: Value, _ newValue: Value) -> Void
    ) -> some Scene { return modifier(ChangeModifier(value, initial, action)) }
    nonisolated public func onChange<Value: Equatable>(
        of value: Value, initial: Bool = false, _ action: @escaping () -> Void
    ) -> some Scene { return modifier(ChangeModifier(value, initial) { _, _ in action() }) }
    nonisolated public func environment<Model: AnyObject & Observable>(_ object: Model?) -> some Scene {
        return modifier(_EnvironmentKeyWritingModifier(keyPath: \.[model: ModelKind<Model>()], value: object))
    }
    nonisolated public func environmentObject<Model: ObservableObject>(_ object: Model) -> some Scene {
        return modifier(_EnvironmentKeyWritingModifier(keyPath: \.[model: ModelKind<Model>()], value: object))
    }
    nonisolated public func persistentSystemOverlays(_ preferredVisibility: Visibility) -> some Scene { return self }
}

extension Group: Scene where Content: Scene {
    public typealias Body = Never
    @inlinable
    nonisolated public init(@SceneBuilder content: () -> Content) { self.content = content() }
    nonisolated public static func _makeScene(
        scene: _GraphValue<Group<Content>>, inputs: _SceneInputs
    ) -> _SceneOutputs { return Content._makeScene(scene: _GraphValue(scene.value.content), inputs: inputs) }
}

@preconcurrency
@MainActor
@propertyWrapper
public struct UIApplicationDelegateAdaptor<DelegateType: NSObject & UIApplicationDelegate>: DynamicProperty {
    public init(_ delegateType: DelegateType.Type = DelegateType.self) {
        RunningApp.delegateClass = delegateType
    }

    public var wrappedValue: DelegateType { return UIApplication.shared.delegate as! DelegateType }
}

extension UIApplicationDelegateAdaptor where DelegateType: ObservableObject {
    public init(_ delegateType: DelegateType.Type = DelegateType.self) {
        RunningApp.delegateClass = delegateType
    }

    public var projectedValue: ObservedObject<DelegateType>.Wrapper { return .init(root: wrappedValue) }
}

extension UIApplicationDelegateAdaptor where DelegateType: Observable {
    public init(_ delegateType: DelegateType.Type = DelegateType.self) {
        RunningApp.delegateClass = delegateType
    }
}

private final class PlainDelegate: UIResponder, UIApplicationDelegate {
    func application(
        _ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]?
    ) -> Bool {
        if let url = options?[.url] as? URL {
            RunningApp.current?.openAfterLaunch(url)
        }
        return true
    }

    func application(
        _ application: UIApplication, open url: URL, options: [UIApplication.OpenURLOptionsKey: Any] = [:]
    ) -> Bool { return deliverURL(url) }

    func application(
        _ application: UIApplication, continue userActivity: NSUserActivity,
        restorationHandler: @escaping ([any UIUserActivityRestoring]?) -> Void
    ) -> Bool { return deliverActivity(userActivity) }

    func application(
        _ application: UIApplication, handleEventsForBackgroundURLSession identifier: String,
        completionHandler: @escaping () -> Void
    ) {
        if !deliverSession(identifier, completionHandler) { completionHandler() }
    }
}

/// The one app that runs, from its start to its end.
@MainActor
final class RunningApp {
    static var current: RunningApp?
    #if canImport(UniformTypeIdentifiers)
        let documentLaunchDesign = KeptValue<DocumentLaunchDesign?>(nil)
    #endif
    /// The program's own delegate, which becomes UIKit's straight away.
    static var delegateClass: (NSObject & UIApplicationDelegate).Type?

    private let evaluate: (EnvironmentValues) -> Void
    private let updates: Updates
    private var environment = EnvironmentValues()
    private var window: UIWindow?
    private var windowNode: ObjectIdentifier?

    var presenter: UIViewController? {
        var controller = window?.rootViewController
        while let presented = controller?.presentedViewController { controller = presented }
        return controller
    }

    static func start<Program: App>(_ app: Program) {
        let updates = Updates()
        let node = Node(updates: updates, parent: nil, kind: Program.self)
        let evaluate = { (environment: EnvironmentValues) in
            node.isStale = false
            node.environment = environment
            var connected = app
            connectProperties(of: &connected, to: node)
            make(node.reading { connected.body }, 0, _SceneInputs(node: node, environment: environment))
        }
        node.again = evaluate
        let running = RunningApp(updates, evaluate)
        current = running
        running.listen()
        let delegate: AnyClass = delegateClass ?? PlainDelegate.self
        _ = UIApplicationMain(CommandLine.argc, CommandLine.unsafeArgv, nil, NSStringFromClass(delegate))
    }

    private init(_ updates: Updates, _ evaluate: @escaping (EnvironmentValues) -> Void) {
        self.updates = updates
        self.evaluate = evaluate
        environment.keepFocusValues()
    }

    private func listen() {
        let phases: [(Notification.Name, ScenePhase)] = [
            (UIApplication.didBecomeActiveNotification, .active),
            (UIApplication.willResignActiveNotification, .inactive),
            (UIApplication.willEnterForegroundNotification, .inactive),
            (UIApplication.didEnterBackgroundNotification, .background),
        ]
        let center = NotificationCenter.default
        _ = center.addObserver(forName: UIApplication.didFinishLaunchingNotification, object: nil, queue: nil) { _ in
            onMain { self.evaluate(self.environment) }
        }
        for (name, phase) in phases {
            _ = center.addObserver(forName: name, object: nil, queue: nil) { _ in onMain { self.enter(phase) } }
        }
    }

    func openAfterLaunch(_ url: URL) {
        updates.afterwards {
            self.window?.layoutIfNeeded()
            _ = deliverURL(url)
        }
    }

    private func enter(_ phase: ScenePhase) {
        guard environment.scenePhase != phase else { return }
        environment.scenePhase = phase
        guard window != nil else { return }
        evaluate(environment)
        updates.finish()
    }

    /// Shows `content` in the window, or changes what is there.
    func show<Content: View>(_ content: Content, _ inputs: _SceneInputs, title: String? = nil) {
        guard windowNode == nil || windowNode == ObjectIdentifier(inputs.node) else { return }
        if let shown = window?.rootViewController as? UIHostingController<Content> {
            shown.title = title
            shown.change(content, inputs.environment)
            return
        }
        windowNode = ObjectIdentifier(inputs.node)
        let screen = UIHostingController(rootView: content)
        screen.environment = inputs.environment
        screen.title = title
        let window = UIWindow(frame: UIScreen.main.bounds)
        window.rootViewController = screen
        self.window = window
        window.makeKeyAndVisible()
    }
}
