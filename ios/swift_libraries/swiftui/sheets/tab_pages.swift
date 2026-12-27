// Displays pages, swipes between them, and reports the selected page.
//
// Used by the page styles of TabView.
// Uses UIKit's page controller and page indicator.
//
// Main parts, in order: standalone indicator, page container, and page changes.

import CoreGraphics
import UIKit

struct PageIndicator: UIViewRepresentable {
    let count: Int
    let selected: Int
    let background: PageIndexViewStyle.BackgroundDisplayMode

    func makeUIView(context: Context) -> UIPageControl { return UIPageControl() }

    func updateUIView(_ control: UIPageControl, context: Context) {
        control.numberOfPages = count
        control.currentPage = selected
        control.backgroundStyle = pageBackground(background)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: UIPageControl, context: Context) -> CGSize? {
        return uiView.size(forNumberOfPages: count)
    }
}

@MainActor
private func pageBackground(_ style: PageIndexViewStyle.BackgroundDisplayMode) -> UIPageControl.BackgroundStyle {
    switch style {
    case .always: return .prominent
    case .interactive: return .minimal
    default: return .automatic
    }
}

@MainActor
final class TabPagesController: UIViewController, UIPageViewControllerDataSource, UIPageViewControllerDelegate {
    private let pages: UIPageViewController
    private let indicator = UIPageControl()
    private let style: PageTabViewStyle.IndexDisplayMode
    private var order: [UIViewController] = []
    private var selected: UIViewController?
    private var dragging = false
    var select: ((UIViewController) -> Void)?

    init(mode: PageTabViewStyle.IndexDisplayMode, vertical: Bool) {
        style = mode
        pages = UIPageViewController(
            transitionStyle: .scroll, navigationOrientation: vertical ? .vertical : .horizontal, options: nil)
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { return nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        pages.dataSource = self
        pages.delegate = self
        addChild(pages)
        view.addSubview(pages.view)
        pages.didMove(toParent: self)
        view.addSubview(indicator)
        indicator.addTarget(self, action: #selector(changedPage), for: .valueChanged)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let bounds = view.bounds
        pages.view.frame = bounds
        let height: CGFloat = 36
        indicator.frame = CGRect(
            0, bounds.size.height - view.safeAreaInsets.bottom - height, bounds.size.width, height)
    }

    func change(
        _ controllers: [UIViewController], selected destination: UIViewController?, environment: EnvironmentValues
    ) {
        order = controllers
        indicator.numberOfPages = controllers.count
        indicator.isHidden = style == .never || (style == .automatic && controllers.count < 2)
        if let style = environment[PageIndexStyleKey.self] as? PageIndexViewStyle {
            indicator.backgroundStyle = pageBackground(style.backgroundDisplayMode)
        }
        guard !dragging else { return }
        guard let destination, let index = order.firstIndex(where: { $0 === destination }) else {
            if selected != nil { pages.setViewControllers(nil, direction: .forward, animated: false) }
            selected = nil
            return
        }
        if selected !== destination {
            let oldIndex = order.firstIndex(where: { $0 === selected })
            let direction: UIPageViewController.NavigationDirection = (oldIndex ?? index) > index ? .reverse : .forward
            pages.setViewControllers([destination], direction: direction, animated: false)
        }
        indicator.currentPage = index
        selected = destination
    }

    @objc private func changedPage() {
        let index = indicator.currentPage
        guard order.indices.contains(index) else { return }
        let destination = order[index]
        let oldIndex = order.firstIndex(where: { $0 === selected }) ?? index
        pages.setViewControllers([destination], direction: index < oldIndex ? .reverse : .forward, animated: true)
        selected = destination
        select?(destination)
    }

    func pageViewController(
        _ pageViewController: UIPageViewController, viewControllerBefore viewController: UIViewController
    ) -> UIViewController? {
        guard let current = order.firstIndex(where: { $0 === viewController }), current > 0 else { return nil }
        return order[current - 1]
    }

    func pageViewController(
        _ pageViewController: UIPageViewController, viewControllerAfter viewController: UIViewController
    ) -> UIViewController? {
        guard let current = order.firstIndex(where: { $0 === viewController }), current + 1 < order.count else {
            return nil
        }
        return order[current + 1]
    }

    func pageViewController(
        _ pageViewController: UIPageViewController, willTransitionTo pendingViewControllers: [UIViewController]
    ) {
        dragging = true
    }

    func pageViewController(
        _ pageViewController: UIPageViewController, didFinishAnimating finished: Bool,
        previousViewControllers: [UIViewController], transitionCompleted completed: Bool
    ) {
        dragging = false
        guard completed, let current = pages.viewControllers?.first,
            let index = order.firstIndex(where: { $0 === current })
        else { return }
        selected = current
        indicator.currentPage = index
        select?(current)
    }
}
