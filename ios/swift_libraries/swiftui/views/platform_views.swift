// UIKit's views inside SwiftUI's, and SwiftUI's screens inside UIKit's.
//
// Used by programs that show a game's own view or screen, and by `scenes.swift` for the first
// screen. Uses `Node` to keep the made view, and `HostingView` to show it.
//
// Main parts, in order: a view's context, `UIViewRepresentable`, the same for view
// controllers, and `UIHostingController`.

import Foundation
import UIKit

@preconcurrency
@MainActor
public struct UIViewRepresentableContext<Representable: UIViewRepresentable> {
    public let coordinator: Representable.Coordinator
    public private(set) var transaction: Transaction
    public let environment: EnvironmentValues
    public func animate(changes: () -> Void, completion: (() -> Void)? = nil) {
        changes()
        completion?()
    }
}

@preconcurrency
@MainActor
public protocol UIViewRepresentable: View where Body == Never {
    associatedtype UIViewType: UIView
    func makeUIView(context: Context) -> UIViewType
    func updateUIView(_ uiView: UIViewType, context: Context)
    static func dismantleUIView(_ uiView: UIViewType, coordinator: Coordinator)
    associatedtype Coordinator = Void
    func makeCoordinator() -> Coordinator
    func _identifiedViewTree(in uiView: UIViewType) -> _IdentifiedViewTree
    func sizeThatFits(_ proposal: ProposedViewSize, uiView: UIViewType, context: Context) -> CGSize?
    func _overrideSizeThatFits(_ size: inout CGSize, in proposedSize: _ProposedSize, uiView: UIViewType)
    func _overrideLayoutTraits(_ layoutTraits: inout _LayoutTraits, for uiView: UIViewType)
    static func _modifyBridgedViewInputs(_ inputs: inout _ViewInputs)
    static func _layoutOptions(_ provider: UIViewType) -> LayoutOptions
    typealias Context = UIViewRepresentableContext<Self>
    typealias LayoutOptions = _PlatformViewRepresentableLayoutOptions
}

extension UIViewRepresentable where Coordinator == Void {
    public func makeCoordinator() -> Coordinator { return () }
}

/// What `node` keeps under `name`, made the first time.
private func kept<Value>(_ node: Node, _ name: String, _ make: () -> Value) -> (value: Value, isNew: Bool) {
    if let known = node.kept[name] as? Kept<Value> { return (known.value, false) }
    let made = make()
    node.kept[name] = Kept(value: made)
    return (made, true)
}

/// The size of a UIKit view: all the room there is, unless its own least size is more.
@MainActor
private func size(of view: UIView, _ offer: ProposedViewSize) -> CGSize {
    let own = view.intrinsicContentSize
    func length(_ offered: CGFloat?, _ own: CGFloat) -> CGFloat {
        guard own >= 0 else { return offered ?? 10 }
        return max(offered ?? own, own)
    }
    return CGSize(width: length(offer.width, own.width), height: length(offer.height, own.height))
}

extension UIViewRepresentable {
    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            var connected = view.value
            node.isPicky = true
            connectProperties(of: &connected, to: node)
            let (coordinator, _) = kept(node, "coordinator") { connected.makeCoordinator() }
            let context = Context(
                coordinator: coordinator, transaction: inputs.transaction, environment: inputs.environment)
            let (shown, isNew) = kept(node, "view") { node.reading { connected.makeUIView(context: context) } }
            if isNew { node.atEnd { onMain { dismantleUIView(shown, coordinator: coordinator) } } }
            node.reading { connected.updateUIView(shown, context: context) }
            let item = Item.showing(shown, inputs) { offer in
                onMain {
                    connected.sizeThatFits(offer, uiView: shown, context: context) ?? size(of: shown, offer)
                }
            }
            return _ViewOutputs { [item] }
        }
    }

    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs)) }

    public static func dismantleUIView(_ uiView: UIViewType, coordinator: Coordinator) {}
    public func _resetUIView(_ uiView: UIViewType, coordinator: Coordinator, destroy: () -> Void) {
        destroy()
    }

    public func _identifiedViewTree(in uiView: UIViewType) -> _IdentifiedViewTree { return .empty }
    public func sizeThatFits(_ proposal: ProposedViewSize, uiView: UIViewType, context: Context) -> CGSize? {
        return nil
    }
    public func _overrideSizeThatFits(
        _ size: inout CGSize, in proposedSize: _ProposedSize, uiView: UIViewType
    ) {}
    public func _overrideLayoutTraits(_ layoutTraits: inout _LayoutTraits, for uiView: UIViewType) {}
    public static func _modifyBridgedViewInputs(_ inputs: inout _ViewInputs) {}
    public static func _layoutOptions(_ provider: UIViewType) -> LayoutOptions { return [] }
    public var body: Never { fatalError("\(Self.self) has no body") }
}

@preconcurrency
@MainActor
public struct UIViewControllerRepresentableContext<Representable: UIViewControllerRepresentable> {
    public let coordinator: Representable.Coordinator
    public private(set) var transaction: Transaction
    public let environment: EnvironmentValues
    public func animate(changes: () -> Void, completion: (() -> Void)? = nil) {
        changes()
        completion?()
    }
}

@preconcurrency
@MainActor
public protocol UIViewControllerRepresentable: View where Body == Never {
    associatedtype UIViewControllerType: UIViewController
    func makeUIViewController(context: Context) -> UIViewControllerType
    func updateUIViewController(_ uiViewController: UIViewControllerType, context: Context)
    static func dismantleUIViewController(_ uiViewController: UIViewControllerType, coordinator: Coordinator)
    associatedtype Coordinator = Void
    func makeCoordinator() -> Coordinator
    func sizeThatFits(
        _ proposal: ProposedViewSize, uiViewController: UIViewControllerType, context: Context
    ) -> CGSize?
    func _identifiedViewTree(in uiViewController: UIViewControllerType) -> _IdentifiedViewTree
    static func _layoutOptions(_ provider: UIViewControllerType) -> LayoutOptions
    typealias Context = UIViewControllerRepresentableContext<Self>
    typealias LayoutOptions = _PlatformViewRepresentableLayoutOptions
}

extension UIViewControllerRepresentable where Coordinator == Void {
    public func makeCoordinator() -> Coordinator { return () }
}

extension UIViewControllerRepresentable {
    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            var connected = view.value
            node.isPicky = true
            connectProperties(of: &connected, to: node)
            let (coordinator, _) = kept(node, "coordinator") { connected.makeCoordinator() }
            let context = Context(
                coordinator: coordinator, transaction: inputs.transaction, environment: inputs.environment)
            let (shown, isNew) = kept(node, "controller") {
                node.reading { connected.makeUIViewController(context: context) }
            }
            if isNew { add(shown, node, coordinator) }
            let shownView: UIView = shown.view
            node.reading { connected.updateUIViewController(shown, context: context) }
            let item = Item.showing(shownView, inputs) { offer in
                onMain {
                    connected.sizeThatFits(offer, uiViewController: shown, context: context)
                        ?? size(of: shownView, offer)
                }
            }
            return _ViewOutputs { [item] }
        }
    }

    /// Makes `shown` a child of the screen it is in, for as long as its node lives.
    private static func add(_ shown: UIViewControllerType, _ node: Node, _ coordinator: Coordinator) {
        if let parent = node.updates.host?.controller {
            parent.addChild(shown)
            node.updates.afterwards { shown.didMove(toParent: parent) }
        }
        node.atEnd {
            onMain {
                shown.willMove(toParent: nil)
                shown.view.removeFromSuperview()
                shown.removeFromParent()
                dismantleUIViewController(shown, coordinator: coordinator)
            }
        }
    }

    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs)) }

    public static func dismantleUIViewController(
        _ uiViewController: UIViewControllerType, coordinator: Coordinator
    ) {}
    public func sizeThatFits(
        _ proposal: ProposedViewSize, uiViewController: UIViewControllerType, context: Context
    ) -> CGSize? { return nil }
    public func _resetUIViewController(
        _ uiViewController: UIViewControllerType, coordinator: Coordinator, destroy: () -> Void
    ) {
        destroy()
    }

    public func _identifiedViewTree(in uiViewController: UIViewControllerType) -> _IdentifiedViewTree {
        return .empty
    }
    public static func _layoutOptions(_ provider: UIViewControllerType) -> LayoutOptions { return [] }
    public var body: Never { fatalError("\(Self.self) has no body") }
}

/// A UIKit screen that shows a SwiftUI view.
@preconcurrency
@MainActor
open class UIHostingController<Content: View>: UIViewController {
    private let hosting = HostingView(frame: UIScreen.main.bounds)
    private var top: Node?
    private var made = _ViewOutputs.none
    private var preferredScheme: ColorScheme?

    public var safeAreaRegions: SafeAreaRegions = .all {
        didSet { hosting.usesContainerSafeArea = safeAreaRegions.contains(.container) }
    }

    public var sizingOptions: UIHostingControllerSizingOptions = [] {
        didSet {
            hosting.measuresIntrinsicSize = sizingOptions.contains(.intrinsicContentSize)
            hosting.invalidateIntrinsicContentSize()
            updateSizeHints()
        }
    }

    private func updateSizeHints() {
        if sizingOptions.contains(.preferredContentSize) {
            let measured = measurePresentation(.unspecified)
            if preferredContentSize != measured { preferredContentSize = measured }
        }
    }

    public var rootView: Content {
        didSet { remake() }
    }

    /// The settings the whole screen starts with.
    var environment = EnvironmentValues()

    func change(_ rootView: Content, _ environment: EnvironmentValues) {
        self.environment = environment
        self.rootView = rootView
    }

    public init(rootView: Content) {
        self.rootView = rootView
        super.init(nibName: nil, bundle: nil)
        connect()
    }

    public init?(coder: NSCoder, rootView: Content) {
        self.rootView = rootView
        super.init(coder: coder)
        connect()
    }

    public required init?(coder: NSCoder) {
        fatalError("init(coder:) must be implemented in a subclass and call super.init(coder:, rootView:)")
    }

    private func connect() {
        hosting.controller = self
        hosting.items = { [weak self] in self?.parts() ?? [] }
        hosting.didArrange = { [weak self] in self?.updateSizeHints() }
        hosting.shortcuts = { [weak self] in self?.made.preference(InstalledShortcutsKey.self) ?? [] }
    }

    /// Makes the view at its first layout, when the size of the screen is known.
    private func parts() -> [Item] {
        if top == nil {
            top = Node(updates: hosting.updates, parent: nil, kind: Content.self)
            hosting.top = top
            makeRoot()
        }
        return made.items()
    }

    private func makeRoot() {
        guard let top else { return }
        hosting.direction = environment.layoutDirection
        var surroundings = environment
        if let preferredScheme { surroundings.colorScheme = preferredScheme }
        made = make(rootView, 0, _ViewInputs(node: top, environment: surroundings))
        hosting.updates.watch(top) { [weak self] in
            guard let self else { return }
            let scheme = self.made.preference(PreferredColorSchemeKey.self)
            guard scheme != self.preferredScheme else { return }
            self.hosting.updates.afterwards { [weak self] in
                guard let self, scheme != self.preferredScheme else { return }
                self.preferredScheme = scheme
                self.hosting.overrideUserInterfaceStyle = scheme?.interfaceStyle ?? .unspecified
                self.remake()
            }
        }
    }

    private func remake() {
        guard top != nil else { return }
        makeRoot()
        if hosting.measuresIntrinsicSize { hosting.invalidateIntrinsicContentSize() }
        hosting.updates.arrangeSoon()
    }

    open override func loadView() {
        hosting.backgroundColor = .systemBackground
        view = hosting
    }

    func measurePresentation(_ proposal: ProposedViewSize) -> CGSize {
        return layered(parts(), .center).size(proposal)
    }

    public func sizeThatFits(in size: CGSize) -> CGSize {
        let own = layered(parts(), .center).size(ProposedViewSize(size))
        // Whole points of the screen: a little less than one of them is too little.
        let scale = UIScreen.main.scale
        func whole(_ length: CGFloat) -> CGFloat { return (length * scale - 0.001).rounded(.up) / scale }
        return CGSize(width: whole(own.width), height: whole(own.height))
    }

    public func _render(seconds: Double) { hosting.updates.carryOut() }

    public var _disableSafeArea: Bool {
        get { return safeAreaRegions.isEmpty }
        set { safeAreaRegions = newValue ? [] : .all }
    }

    func walkIdentifiedViews(_ body: (_IdentifiedViewProxy) -> Void) {
        for part in parts() {
            for identity in part.identities {
                body(_IdentifiedViewProxy(identifier: identity))
            }
        }
    }

    func viewDebugData() -> [_ViewDebug.Data] {
        _ = parts()
        return top?.childrenInOrder.map { _ViewDebug.Data($0) } ?? []
    }

    deinit {
        // What changed before it went is still told of.
        DispatchQueue.main.async { [top, hosting] in
            hosting.updates.carryOut()
            top?.end()
        }
    }
}


extension UIView {
    @MainActor @preconcurrency
    public static func animate(_ animation: Animation, changes: () -> Void, completion: (() -> Void)? = nil) {
        if let completion {
            withAnimation(animation, changes, completion: completion)
        } else {
            withAnimation(animation, changes)
        }
    }
}
