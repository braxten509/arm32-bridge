// Shows a page's bars through its UIKit navigation item and toolbar.
//
// Used by the navigation controller on the current page.
// Uses UIKit for bar layout, back buttons, appearances, and keyboard bars.
//
// Main parts, in order: page settings, bar items, title controls, and bar appearances.

import UIKit

private struct BarPartIdentity: Hashable {
    let group: AnyHashable
    let index: Int
}

@MainActor
extension NavigationPage {
    func readChrome() {
        var current = NavigationChrome()
        outputs.preference(NavigationChromeKey.self).forEach { $0(&current) }
        chrome = current
        navigationItem.title = current.removed.contains(.title) ? nil : current.title
        if #available(iOS 26.0, *) {
            navigationItem.perform(NSSelectorFromString("setSubtitle:"), with: current.subtitle)
        }
        switch current.displayMode {
        case .large: navigationItem.largeTitleDisplayMode = .always
        case .inline, .inlineLarge: navigationItem.largeTitleDisplayMode = .never
        default: navigationItem.largeTitleDisplayMode = .automatic
        }
        navigationItem.setHidesBackButton(current.hidesBack, animated: false)
        if #available(iOS 14.0, *) {
            navigationItem.backButtonDisplayMode = current.role == .editor ? .minimal : .default
        }
    }

    func updateBarContents(_ coordinator: NavigationCoordinator) {
        var grouped: [ToolbarItemPlacement: [UIBarButtonItem]] = [:]
        var used = Set<AnyHashable>()
        var principal: UIView?
        deferredMenus = []
        for entry in chrome.items {
            let whereShown = entry.settings.placement
            switch entry.settings.kind {
            case let .spacer(sizing):
                let item = barItem(entry.key, &used) {
                    let space: UIBarButtonItem.SystemItem = sizing.expands ? .flexibleSpace : .fixedSpace
                    return UIBarButtonItem(barButtonSystemItem: space, target: nil, action: nil)
                }
                if !sizing.expands { item.width = 8 }
                grouped[whereShown, default: []].append(item)
            case let .view(_, separate):
                guard let outputs = entry.outputs else { continue }
                let items = outputs.items()
                let groups = separate ? items.map { [$0] } : [items]
                for (index, items) in groups.enumerated() where !items.isEmpty {
                    let key = AnyHashable(BarPartIdentity(group: entry.key, index: index))
                    let barView = makeBarView(key, items, entry.settings.margins)
                    if let source = entry.settings.transitionSource { coordinator.rememberSource(barView, for: source) }
                    if whereShown == .principal || whereShown == ._title || whereShown == .largeTitle {
                        used.insert(key)
                        principal = barView
                    } else {
                        let item = barItem(key, &used) { UIBarButtonItem(customView: barView) }
                        grouped[whereShown, default: []].append(item)
                    }
                }
            case .titleMenu:
                if let outputs = entry.outputs, !outputs.items().isEmpty {
                    deferredMenus.append(outputs)
                }
            case .overflow:
                if let outputs = entry.outputs, !outputs.items().isEmpty {
                    let item = barItem(entry.key, &used) {
                        let target = BarMenuTarget(page: self, outputs: outputs)
                        return UIBarButtonItem(customView: target.button)
                    }
                    if let button = item.customView as? BarMenuButton { button.menuTarget?.outputs = outputs }
                    grouped[whereShown, default: []].append(item)
                }
            case let .system(kind):
                guard !chrome.removed.contains(kind) else { continue }
                if kind == .title {
                    if let title = chrome.title, whereShown != .principal && whereShown != .automatic {
                        let item = barItem(entry.key, &used) {
                            UIBarButtonItem(title: title, style: .plain, target: nil, action: nil)
                        }
                        item.title = title
                        grouped[whereShown, default: []].append(item)
                    }
                } else if kind == .search {
                    if let search, whereShown != .principal && whereShown != .automatic {
                        let item = barItem(entry.key, &used) {
                            search.activationItem()
                        }
                        grouped[whereShown, default: []].append(item)
                    }
                }
            }
        }
        toolbarItemsByIdentity = toolbarItemsByIdentity.filter { used.contains($0.key) }
        barHosts = barHosts.filter { used.contains($0.key) }
        barItemsByPlacement = grouped
        let leading = grouped[.navigationBarLeading, default: []] + grouped[.navigation, default: []]
            + grouped[.cancellationAction, default: []]
        let trailing = grouped[.navigationBarTrailing, default: []] + grouped[.primaryAction, default: []]
            + grouped[.confirmationAction, default: []] + grouped[.automatic, default: []]
            + grouped[.secondaryAction, default: []] + grouped[.destructiveAction, default: []]
            + grouped[.topBarPinnedTrailing, default: []]
        navigationItem.leftItemsSupplementBackButton = true
        if navigationItem.leftBarButtonItems != leading { navigationItem.leftBarButtonItems = leading }
        if navigationItem.rightBarButtonItems != trailing { navigationItem.rightBarButtonItems = trailing }
        let bottom = grouped[.bottomBar, default: []] + grouped[.status, default: []]
        if toolbarItems != bottom { toolbarItems = bottom }
        let titleView = principal ?? makeTitleControl()
        if navigationItem.titleView !== titleView { navigationItem.titleView = titleView }
    }

    private func barItem(_ key: AnyHashable, _ used: inout Set<AnyHashable>,
                         _ build: () -> UIBarButtonItem) -> UIBarButtonItem {
        used.insert(key)
        if let known = toolbarItemsByIdentity[key] { return known }
        let item = build()
        toolbarItemsByIdentity[key] = item
        return item
    }

    private func makeBarView(_ key: AnyHashable, _ items: [Item], _ margins: Bool) -> NavigationParts {
        let barView = barHosts[key] ?? NavigationParts()
        barHosts[key] = barView
        barView.items = { items }
        barView.direction = direction
        let natural = layered(items, .center).size(.unspecified)
        let width = max(margins ? 32 : 0, natural.width)
        let height = max(margins ? 32 : 0, natural.height)
        let size = CGSize(width: width.isFinite ? width : 44, height: height.isFinite ? height : 44)
        if barView.bounds.size != size { barView.frame = CGRect(origin: .zero, size: size) }
        barView.arrangeItems()
        return barView
    }

    private func makeTitleControl() -> UIView? {
        guard !deferredMenus.isEmpty || chrome.rename != nil || chrome.titleBinding != nil || chrome.subtitle != nil
        else { return nil }
        let target = titleControl ?? NavigationTitleControl(page: self)
        titleControl = target
        target.update()
        return target
    }

    func installKeyboardToolbar() {
        let entries = barItemsByPlacement[.keyboard, default: []]
        guard !entries.isEmpty || keyboardBar != nil else { return }
        let bar = keyboardBar ?? UIToolbar()
        keyboardBar = entries.isEmpty ? nil : bar
        if bar.items != entries { bar.items = entries }
        bar.frame.size = CGSize(width: host.bounds.size.width, height: 44)
        func apply(_ view: UIView) {
            if let field = view as? UITextField, field.inputAccessoryView === bar || field.inputAccessoryView == nil {
                if field.inputAccessoryView !== keyboardBar {
                    field.inputAccessoryView = keyboardBar
                    if field.isFirstResponder { field.reloadInputViews() }
                }
            } else if let text = view as? UITextView,
                text.inputAccessoryView === bar || text.inputAccessoryView == nil
            {
                if text.inputAccessoryView !== keyboardBar {
                    text.inputAccessoryView = keyboardBar
                    if text.isFirstResponder { text.reloadInputViews() }
                }
            }
            view.subviews.forEach(apply)
        }
        apply(host)
    }
}

@MainActor
final class NavigationTitleControl: UIButton {
    weak var page: NavigationPage?

    init(page: NavigationPage) {
        self.page = page
        super.init(frame: .zero)
        addTarget(self, action: #selector(open), for: .touchUpInside)
    }

    required init?(coder: NSCoder) { return nil }

    func update() {
        guard let page else { return }
        let title = page.chrome.title ?? ""
        let subtitle = page.chrome.subtitle
        let menu = !page.deferredMenus.isEmpty || page.chrome.rename != nil || page.chrome.titleBinding != nil
        let words = (menu ? title + "  ⌄" : title) + (subtitle.map { "\n" + $0 } ?? "")
        let styled = NSMutableAttributedString(string: words, attributes: [
            .font: UIFont.systemFont(ofSize: 17, weight: .semibold), .foregroundColor: UIColor.label
        ])
        if let subtitle {
            styled.addAttributes([.font: UIFont.systemFont(ofSize: 12), .foregroundColor: UIColor.secondaryLabel],
                                 range: NSRange(location: styled.length - (subtitle as NSString).length,
                                                length: (subtitle as NSString).length))
        }
        titleLabel?.numberOfLines = 2
        titleLabel?.textAlignment = .center
        setAttributedTitle(styled, for: .normal)
        accessibilityLabel = title
        isUserInteractionEnabled = menu
        sizeToFit()
    }

    @objc private func open() {
        guard let page else { return }
        if !page.deferredMenus.isEmpty {
            presentToolbarMenu(from: self, in: page, outputs: page.deferredMenus)
        } else if let rename = page.chrome.rename {
            rename()
        } else if let binding = page.chrome.titleBinding {
            let alert = UIAlertController(title: "Rename", message: nil, preferredStyle: .alert)
            alert.addTextField { $0.text = binding.wrappedValue }
            alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
            alert.addAction(UIAlertAction(title: "Done", style: .default) { [weak alert] _ in
                if let changed = alert?.textFields?.first?.text { binding.wrappedValue = changed }
            })
            page.present(alert, animated: true)
        }
    }
}

@MainActor
final class BarMenuButton: UIButton {
    var menuTarget: BarMenuTarget?
}

@MainActor
final class BarMenuTarget: NSObject {
    weak var page: NavigationPage?
    weak var anchor: BarMenuButton?
    var outputs: _ViewOutputs

    init(page: NavigationPage, outputs: _ViewOutputs) {
        self.page = page
        self.outputs = outputs
        super.init()
    }

    var button: BarMenuButton {
        let button = BarMenuButton(type: .system)
        button.menuTarget = self
        anchor = button
        button.frame = CGRect(0, 0, 44, 44)
        button.setImage(UIImage(systemName: "ellipsis.circle"), for: .normal)
        button.accessibilityLabel = "More"
        button.addTarget(self, action: #selector(open), for: .touchUpInside)
        return button
    }

    @objc private func open() {
        guard let page, let anchor else { return }
        presentToolbarMenu(from: anchor, in: page, outputs: [outputs])
    }
}

@MainActor
private func presentToolbarMenu(from anchor: UIView, in page: NavigationPage, outputs: [_ViewOutputs]) {
    let menu = UIViewController()
    let host = NavigationParts()
    host.direction = page.direction
    let contents = outputs.flatMap { $0.items() }
    host.items = { [navigationSearchLayout([], contents, spacing: 10)] }
    host.backgroundColor = .secondarySystemBackground
    menu.view = host
    menu.modalPresentationStyle = .popover
    menu.preferredContentSize = CGSize(width: 250, height: max(44, CGFloat(contents.count) * 44))
    menu.popoverPresentationController?.sourceView = anchor
    menu.popoverPresentationController?.sourceRect = anchor.bounds
    page.present(menu, animated: true)
}

@MainActor
extension NavigationCoordinator {
    func applyChrome() {
        guard let current = pages.last else { return }
        current.readChrome()
        current.applySearch(visible: !current.chrome.removed.contains(.search))
        current.updateBarContents(self)
        current.installKeyboardToolbar()
        let settings = current.chrome.bars[.navigationBar] ?? NavigationBarSettings()
        let bottom = current.chrome.bars[.bottomBar] ?? NavigationBarSettings()
        let status = current.chrome.bars[.statusBar]
        let toolbarVisible = bottom.visibility == .visible ||
            (bottom.visibility != .hidden && !(current.toolbarItems ?? []).isEmpty)
        if controller.isNavigationBarHidden != (settings.visibility == .hidden) {
            controller.setNavigationBarHidden(settings.visibility == .hidden, animated: false)
        }
        if controller.isToolbarHidden == toolbarVisible {
            controller.setToolbarHidden(!toolbarVisible, animated: false)
        }
        let hidesStatus = current.chrome.hidesStatus || status?.visibility == .hidden
        if controller.hidesStatus != hidesStatus {
            controller.hidesStatus = hidesStatus
            controller.setNeedsStatusBarAppearanceUpdate()
        }
        if controller.hidesOverlays != current.chrome.hidesOverlays {
            controller.hidesOverlays = current.chrome.hidesOverlays
            controller.setNeedsUpdateOfHomeIndicatorAutoHidden()
        }
        applyBarAppearance(settings, bottom: bottom)
        if let tab = controller.tabBarController, let settings = current.chrome.bars[.tabBar] {
            tab.tabBar.isHidden = settings.visibility == .hidden
            tab.tabBar.overrideUserInterfaceStyle = traitStyle(settings.scheme)
            let appearance = UITabBarAppearance()
            dress(appearance, settings)
            tab.tabBar.standardAppearance = appearance
            if #available(iOS 15.0, *) { tab.tabBar.scrollEdgeAppearance = appearance }
        }
    }

    private func applyBarAppearance(_ top: NavigationBarSettings, bottom: NavigationBarSettings) {
        let navigation = UINavigationBarAppearance()
        dress(navigation, top)
        let edge = UINavigationBarAppearance()
        dress(edge, top, edge: true)
        controller.navigationBar.standardAppearance = navigation
        controller.navigationBar.compactAppearance = navigation
        controller.navigationBar.scrollEdgeAppearance = edge
        controller.navigationBar.overrideUserInterfaceStyle = traitStyle(top.scheme)
        let toolbar = UIToolbarAppearance()
        dress(toolbar, bottom)
        controller.toolbar.standardAppearance = toolbar
        controller.toolbar.compactAppearance = toolbar
        controller.toolbar.overrideUserInterfaceStyle = traitStyle(bottom.scheme)
        let style: UIStatusBarStyle = top.scheme == .dark ? .lightContent : .default
        if controller.statusStyle != style {
            controller.statusStyle = style
            controller.setNeedsStatusBarAppearanceUpdate()
        }
    }
}

private func traitStyle(_ scheme: ColorScheme?) -> UIUserInterfaceStyle {
    switch scheme {
    case .light: return .light
    case .dark: return .dark
    default: return .unspecified
    }
}

@MainActor
private func dress(_ appearance: UIBarAppearance, _ settings: NavigationBarSettings, edge: Bool = false) {
    if settings.backgroundVisibility == .hidden ||
        (edge && settings.backgroundVisibility == .automatic && settings.background == nil) {
        appearance.configureWithTransparentBackground()
        return
    }
    appearance.configureWithDefaultBackground()
    if let paint = settings.background {
        if let material = paint.material { appearance.backgroundEffect = UIBlurEffect(style: material) }
        if let color = paint.color {
            appearance.backgroundColor = color.uiColor.withAlphaComponent(CGFloat(paint.opacity))
        }
    }
}
