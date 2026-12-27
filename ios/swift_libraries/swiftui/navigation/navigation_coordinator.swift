// Keeps the visible UIKit stack and the app's path in step.
//
// Used by stacks, links, and split columns.
// Uses page preferences and the UIKit navigation delegate.
//
// Main parts, in order: page identities, stack changes, and back navigation.

import UIKit

private enum NavigationRoute: Hashable {
    case root
    case value(Int, NavigationValueKey)
    case binding(Int, AnyHashable)
    case link(Int)
    case column(NavigationSplitViewColumn)
}

private struct NavigationValueKey: Hashable {
    let type: ObjectIdentifier
    let value: AnyHashable

    init(_ value: NavigationValue) {
        type = value.type
        self.value = value.value
    }
}

@MainActor
final class NavigationCoordinator: NSObject, UINavigationControllerDelegate {
    let controller = SwiftNavigationController(navigationBarClass: nil, toolbarClass: nil)
    private weak var node: Node?
    private var localPath: [NavigationValue] = []
    var path: NavigationPathBinding?
    var split: CompactNavigationColumns?
    private var keys: [NavigationRoute] = []
    private(set) var pages: [NavigationPage] = []
    private var dismissals: [Int: () -> Void] = [:]
    private var direct: [(key: Int, anchor: Int, page: AnyView)] = []
    private var working = false
    private var refreshQueued = false
    private var activeBindings: [Int: AnyHashable] = [:]
    private var shownValues: [NavigationValue] = []
    private var sourceViews: [MatchedPlaceKey: UIView] = [:]

    init(_ node: Node) {
        self.node = node
        super.init()
        controller.delegate = self
        controller.navigationBar.prefersLargeTitles = true
    }

    func attach(to parent: UIViewController?) {
        guard let parent else { return }
        parent.addChild(controller)
        node?.updates.afterwards { [weak self, weak parent] in
            guard let self, let parent, self.controller.parent === parent else { return }
            self.controller.didMove(toParent: parent)
        }
    }

    func detach() {
        controller.willMove(toParent: nil)
        controller.view.removeFromSuperview()
        controller.removeFromParent()
    }

    func makePages(root: AnyView, inputs: _ViewInputs) {
        let old = Dictionary(uniqueKeysWithValues: zip(keys, pages))
        let values = path?.read() ?? localPath
        shownValues = values
        keys = []
        pages = []
        dismissals = [:]
        activeBindings = [:]
        var registrations: [NavigationDestination] = []

        func add(_ view: AnyView, route: NavigationRoute, dismiss: (() -> Void)? = nil) {
            let page = old[route] ?? NavigationPage()
            var pageInputs = inputs
            pageInputs.around = inputs.around.alone
            pageInputs.around.scrolled = nil
            pageInputs.environment[NavigationPageKey.self] = NavigationPageContext(stack: self, page: page)
            if !pages.isEmpty {
                pageInputs.environment.setLeave { [weak self, weak page] in
                    if let page { onMain { self?.back(from: page) } }
                }
            }
            page.inheritedSearch = pages.isEmpty ? pageInputs.environment[NavigationSearchFieldKey.self] : nil
            page.direction = pageInputs.environment.layoutDirection
            page.outputs = make(view.navigationContainerBackground(inSplit: split != nil), route, pageInputs)
            page.node = inputs.node.child(at: route)
            registrations.append(contentsOf: page.outputs.preference(NavigationDestinationKey.self).destinations)
            if let dismiss { dismissals[pages.count] = dismiss }
            keys.append(route)
            pages.append(page)
        }

        if let split {
            for column in split.visibleColumns() {
                if let view = split.view(column) { add(view, route: .column(column)) }
            }
        } else {
            add(root, route: .root)
        }
        for (index, value) in values.enumerated() {
            guard let destination = registrations.last(where: { $0.type == value.type }),
                let view = destination.view(value.value) else { break }
            add(view, route: .value(index, NavigationValueKey(value)))
        }

        direct.removeAll { $0.anchor >= pages.count }
        for link in direct {
            add(link.page, route: .link(link.key), dismiss: { [weak self] in
                self?.direct.removeAll { $0.key == link.key }
            })
        }

        var visited = Set<Int>()
        var index = 0
        while index < pages.count {
            let presentations = pages[index].outputs.preference(NavigationPresentationKey.self)
            index += 1
            for record in presentations where visited.insert(record.key).inserted {
                guard let identity = record.identity, let view = record.view else { continue }
                activeBindings[record.key] = identity
                add(view, route: .binding(record.key, identity), dismiss: record.dismiss)
            }
        }

        for (index, page) in pages.enumerated() { page.node?.setAway(index != pages.count - 1) }
        let animated = !inputs.transaction.disablesAnimations && !controller.viewControllers.isEmpty
        applyPages(animated: animated)
    }

    private func applyPages(animated: Bool) {
        working = true
        defer { working = false }
        let current = controller.viewControllers
        let differs = current.count != pages.count || zip(current, pages).contains { $0.0 !== $0.1 }
        guard differs else { return }
        pages.forEach { $0.readChrome() }
        if pages.count == current.count + 1, !current.isEmpty,
           zip(current, pages).allSatisfy({ $0.0 === $0.1 }), let page = pages.last {
            controller.pushViewController(page, animated: animated)
        } else if current.count == pages.count + 1, zip(current, pages).allSatisfy({ $0.0 === $0.1 }) {
            controller.popViewController(animated: animated)
        } else {
            controller.setViewControllers(pages, animated: animated)
        }
        applyChrome()
    }

    func refresh() {
        guard !working else { return }
        applyChrome()
        pages.last?.updatePage()
        let newest = pages.flatMap { $0.outputs.preference(NavigationPresentationKey.self) }
        let bindings = newest.reduce(into: [Int: AnyHashable]()) { $0[$1.key] = $1.identity }
        let registered = Set(pages.flatMap { $0.outputs.preference(NavigationDestinationKey.self).destinations }
            .map(\.type))
        let nextValue = keys.compactMap { route -> Int? in
            if case let .value(index, _) = route { return index }
            return nil
        }.count
        let canOpen = nextValue < shownValues.count && registered.contains(shownValues[nextValue].type)
        if bindings != activeBindings || canOpen {
            guard !refreshQueued else { return }
            refreshQueued = true
            node?.updates.afterwards { [weak self] in
                onMain {
                    self?.refreshQueued = false
                    self?.node?.becomeStale()
                }
            }
        }
    }

    func open(_ value: NavigationValue, from page: NavigationPage?) {
        if let split, let page, let index = pages.firstIndex(where: { $0 === page }),
           case let .column(column) = keys[index],
           !page.outputs.preference(NavigationDestinationKey.self).destinations.contains(where: {
               $0.type == value.type
           }), split.advance(from: column) {
            node?.becomeStale()
            return
        }
        let values = (path?.read() ?? localPath) + [value]
        if let path {
            if !path.write(values) { return }
        } else {
            localPath = values
        }
        node?.becomeStale()
    }

    func open(_ page: AnyView, key: Int, from source: NavigationPage?, detail: Bool) {
        let anchor = source.flatMap { source in pages.firstIndex { $0 === source } } ?? 0
        if !direct.contains(where: { $0.key == key }) {
            if detail && split != nil { direct.removeAll { $0.anchor >= anchor } }
            direct.append((key, anchor, page))
        }
        node?.becomeStale()
    }

    func rememberSource(_ view: UIView, for key: MatchedPlaceKey) { sourceViews[key] = view }
    func transitionSource(_ key: MatchedPlaceKey) -> UIView? { return sourceViews[key] }

    private func back(from page: NavigationPage) {
        guard let index = pages.firstIndex(where: { $0 === page }), index > 0 else { return }
        discardPages(after: index - 1)
    }

    private func discardPages(after index: Int) {
        guard index < pages.count - 1 else { return }
        let remains = keys.prefix(index + 1)
        if case let .column(column) = remains.last { split?.select(column) }
        var values = path?.read() ?? localPath
        let firstRemovedValue = keys.dropFirst(index + 1).compactMap { route -> Int? in
            if case let .value(index, _) = route { return index }
            return nil
        }.min()
        if let firstRemovedValue, firstRemovedValue < values.count {
            values.removeLast(values.count - firstRemovedValue)
            if let path { _ = path.write(values) } else { localPath = values }
        }
        for removed in (index + 1..<pages.count).reversed() { dismissals[removed]?() }
        node?.becomeStale()
    }

    func navigationController(
        _ navigationController: UINavigationController, didShow viewController: UIViewController, animated: Bool
    ) {
        guard !working, let index = pages.firstIndex(where: { $0 === viewController }),
              !navigationController.viewControllers.contains(where: { $0 === pages.last }) else { return }
        node?.updates.afterwards { [weak self, weak viewController] in
            onMain {
                guard self?.controller.topViewController === viewController else { return }
                self?.discardPages(after: index)
            }
        }
    }

    func navigationController(
        _ navigationController: UINavigationController,
        animationControllerFor operation: UINavigationController.Operation,
        from fromController: UIViewController, to toController: UIViewController
    ) -> (any UIViewControllerAnimatedTransitioning)? {
        let page = (operation == .pop ? fromController : toController) as? NavigationPage
        guard let transition = page?.chrome.transition else { return nil }
        return transition.animator(operation: operation, navigation: self)
    }
}
