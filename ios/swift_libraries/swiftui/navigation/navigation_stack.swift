// Shows a root and the pages opened on top of it.
//
// Used by navigation stacks, compact split views, and links.
// Uses UIKit's navigation controller and the view tree's layout and update passes.
//
// Main parts, in order: NavigationStack, the stack view, the page host, and the controller.

import UIKit

nonisolated public struct NavigationStack<Data, Root: View>: View {
    private let root: Root
    private let path: NavigationPathBinding?

    public init(@ViewBuilder root: () -> Root) where Data == NavigationPath {
        self.root = root()
        path = nil
    }

    public init(path: Binding<NavigationPath>, @ViewBuilder root: () -> Root) where Data == NavigationPath {
        self.root = root()
        self.path = NavigationPathBinding(path)
    }

    public init(path: Binding<Data>, @ViewBuilder root: () -> Root)
    where Data: MutableCollection & RandomAccessCollection & RangeReplaceableCollection, Data.Element: Hashable {
        self.root = root()
        self.path = NavigationPathBinding(path)
    }

    public var body: some View { return NavigationStackContent(root: AnyView(root), path: path) }
}

final class NavigationPageContext {
    weak var stack: NavigationCoordinator?
    weak var page: NavigationPage?

    init(stack: NavigationCoordinator, page: NavigationPage) {
        self.stack = stack
        self.page = page
    }
}

struct NavigationPageKey: EnvironmentKey {
    static let defaultValue: NavigationPageContext? = nil
}

nonisolated struct NavigationStackContent: View {
    typealias Body = Never
    let root: AnyView
    var path: NavigationPathBinding?
    var split: CompactNavigationColumns?

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            let coordinator: NavigationCoordinator
            if let known = node.kept["navigation"] as? NavigationCoordinator {
                coordinator = known
            } else {
                coordinator = NavigationCoordinator(node)
                node.kept["navigation"] = coordinator
                let parent: UIViewController? = inputs.environment[NavigationPageKey.self]?.page
                    ?? node.updates.host?.controller
                coordinator.attach(to: parent)
                node.atEnd { onMain { coordinator.detach() } }
            }
            coordinator.path = view.value.path
            coordinator.split = view.value.split
            node.reading { coordinator.makePages(root: view.value.root, inputs: inputs) }
            node.updates.watch(node) { [weak coordinator] in onMain { coordinator?.refresh() } }
            let shown: UIView = coordinator.controller.view
            let item = Item.showing(shown, inputs) { offer in
                return CGSize(width: offer.width ?? 10, height: offer.height ?? 10)
            }
            return _ViewOutputs(items: { [item] }, preferences: { key in
                if key == ObjectIdentifier(NavigationDestinationKey.self) ||
                    key == ObjectIdentifier(NavigationPresentationKey.self) ||
                    key == ObjectIdentifier(NavigationChromeKey.self) ||
                    key == ObjectIdentifier(NavigationSearchKey.self) { return [] }
                return coordinator.pages.last?.outputs.preferences(key) ?? []
            })
        }
    }
}

@MainActor
final class NavigationPage: UIViewController {
    let host = NavigationParts()
    var outputs = _ViewOutputs.none
    weak var node: Node?
    var chrome = NavigationChrome()
    var search: NavigationSearchDriver?
    var inheritedSearch: SearchFieldRecord?
    var direction = LayoutDirection.leftToRight
    var deferredMenus: [_ViewOutputs] = []
    var titleControl: NavigationTitleControl?
    var keyboardBar: UIToolbar?
    var barHosts: [AnyHashable: NavigationParts] = [:]
    var toolbarItemsByIdentity: [AnyHashable: UIBarButtonItem] = [:]
    var barItemsByPlacement: [ToolbarItemPlacement: [UIBarButtonItem]] = [:]

    override func loadView() {
        view = host
        host.items = { [weak self] in
            guard let self else { return [] }
            let contents = self.outputs.items()
            let accessory = self.search?.accessoryContent() ?? []
            return accessory.isEmpty ? contents : [navigationSearchLayout(contents, accessory)]
        }
        host.backgroundColor = .systemBackground
    }

    func updatePage() {
        host.direction = direction
        host.arrangeItems()
        barHosts.values.forEach { $0.arrangeItems() }
    }
}

@MainActor
final class NavigationParts: PartsView {
    var items: () -> [Item] = { [] }
    var direction = LayoutDirection.leftToRight

    override func layoutSubviews() {
        super.layoutSubviews()
        arrangeItems()
    }

    override func safeAreaInsetsDidChange() {
        super.safeAreaInsetsDidChange()
        setNeedsLayout()
    }

    func arrangeItems() {
        guard bounds.size != .zero else { return }
        arrange {
            let whole = layered(items(), .center)
            let inset = safeAreaInsets
            let free = CGRect(inset.left, inset.top, max(0, bounds.size.width - inset.left - inset.right),
                              max(0, bounds.size.height - inset.top - inset.bottom))
            var look = Look()
            if free != bounds { look.room = SafeRoom(inner: free, outer: bounds) }
            whole.place(aligned(whole, ProposedViewSize(free.size), in: free, .center),
                        look.turned(direction, in: bounds), self)
        }
    }
}

@MainActor
final class SwiftNavigationController: UINavigationController {
    var hidesStatus = false
    var hidesOverlays = false
    var statusStyle = UIStatusBarStyle.default

    override var prefersStatusBarHidden: Bool { return hidesStatus }
    override var preferredStatusBarStyle: UIStatusBarStyle { return statusStyle }
    override var prefersHomeIndicatorAutoHidden: Bool { return hidesOverlays }
    override var childForStatusBarHidden: UIViewController? { return nil }
    override var childForStatusBarStyle: UIViewController? { return nil }
}
