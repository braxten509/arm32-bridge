// Small values of view controllers and navigation items: views loaded on use, titles, and renaming.
//
// Used by view controllers and navigation bars.
// Uses the navigation item's Objective-C calls, named here by their selectors.
//
// Main parts, in order: views loaded on use, the bar's shrinking, styled titles, and renaming.

import Foundation
import ObjectiveC

extension UIViewController {
    @propertyWrapper public struct ViewLoading<Value> {
        private var stored: Value?

        @available(*, unavailable, message: "Use this wrapper on a UIViewController property")
        public var wrappedValue: Value {
            get { stored! }
            set { stored = newValue }
        }

        public init() { stored = nil }

        public init(wrappedValue: Value) { stored = wrappedValue }

        public static subscript<EnclosingSelf>(
            _enclosingInstance observed: EnclosingSelf,
            wrapped wrappedKeyPath: ReferenceWritableKeyPath<EnclosingSelf, Value>,
            storage storageKeyPath: ReferenceWritableKeyPath<EnclosingSelf, UIViewController.ViewLoading<Value>>
        ) -> Value where EnclosingSelf: UIViewController {
            get {
                if observed[keyPath: storageKeyPath].stored == nil {
                    MainActor.assumeIsolated { observed.loadViewIfNeeded() }
                }
                return observed[keyPath: storageKeyPath].stored!
            }
            set {
                MainActor.assumeIsolated { observed.loadViewIfNeeded() }
                observed[keyPath: storageKeyPath].stored = newValue
            }
        }
    }

    @MainActor @preconcurrency public func setContentScrollView(_ scrollView: UIScrollView?) {
        setContentScrollView(scrollView, for: .all)
    }
}

public struct UIBarMinimization: Hashable, Sendable {
    public var minimizationBehavior: UIBarMinimizationBehavior
    public var safeAreaAdjustment: UIBarMinimizationSafeAreaAdjustment
    public var restorationBehavior: UIBarMinimizationRestorationBehavior

    public init() {
        minimizationBehavior = .automatic
        safeAreaAdjustment = .automatic
        restorationBehavior = .automatic
    }
}

@objc private protocol StyledTitles {
    var attributedTitle: NSAttributedString? { get set }
    var attributedSubtitle: NSAttributedString? { get set }
    var largeAttributedSubtitle: NSAttributedString? { get set }
}

private final class NavigationChoices {
    var titles: [String: NSAttributedString] = [:]
    var minimization = UIBarMinimization()
    var renaming: RenameAdapter?
}

private var choicesKey: UInt8 = 0

extension UINavigationItem {
    private var choices: NavigationChoices {
        if let choices = objc_getAssociatedObject(self, &choicesKey) as? NavigationChoices { return choices }
        let choices = NavigationChoices()
        objc_setAssociatedObject(self, &choicesKey, choices, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        return choices
    }

    private func styled(_ name: String) -> AttributedString? {
        choices.titles[name].flatMap { try? AttributedString($0, including: \.uiKit) }
    }

    private func setStyled(_ value: AttributedString?, _ name: String, _ selector: String) {
        let styled = value.flatMap { try? NSAttributedString($0, including: \.uiKit) }
        choices.titles[name] = styled
        if responds(to: Selector((selector))) { _ = perform(Selector((selector)), with: styled) }
    }

    @MainActor @preconcurrency public var attributedTitle: AttributedString? {
        get { styled("title") }
        set { setStyled(newValue, "title", "setAttributedTitle:") }
    }

    @MainActor @preconcurrency public var attributedSubtitle: AttributedString? {
        get { styled("subtitle") }
        set { setStyled(newValue, "subtitle", "setAttributedSubtitle:") }
    }

    @MainActor @preconcurrency public var largeAttributedSubtitle: AttributedString? {
        get { styled("largeSubtitle") }
        set { setStyled(newValue, "largeSubtitle", "setLargeAttributedSubtitle:") }
    }

    @MainActor @preconcurrency public var navigationBarMinimization: UIBarMinimization {
        get { choices.minimization }
        set { choices.minimization = newValue }
    }

    @MainActor @preconcurrency weak public var renameDelegate: (any UINavigationItemRenameDelegate)? {
        get { choices.renaming?.delegate }
        set(renameDelegate) {
            let adapter = renameDelegate.map { RenameAdapter($0) }
            choices.renaming = adapter
            let selector = Selector(("setRenameDelegate:"))
            if responds(to: selector) { _ = perform(selector, with: adapter) }
        }
    }
}

@MainActor @preconcurrency public protocol UINavigationItemRenameDelegate: AnyObject {
    func navigationItem(_: UINavigationItem, didEndRenamingWith title: String)
    func navigationItemShouldBeginRenaming(_: UINavigationItem) -> Bool
    func navigationItem(
        _: UINavigationItem, willBeginRenamingWith suggestedTitle: String, selectedRange: Range<String.Index>
    ) -> (String, Range<String.Index>)
    func navigationItem(_: UINavigationItem, shouldEndRenamingWith title: String) -> Bool
}

extension UINavigationItemRenameDelegate {
    public func navigationItemShouldBeginRenaming(_ navigationItem: UINavigationItem) -> Bool { true }

    public func navigationItem(
        _ navigationItem: UINavigationItem, willBeginRenamingWith suggestedTitle: String,
        selectedRange: Range<String.Index>
    ) -> (String, Range<String.Index>) {
        (suggestedTitle, selectedRange)
    }

    public func navigationItem(_ navigationItem: UINavigationItem, shouldEndRenamingWith title: String) -> Bool {
        !title.isEmpty
    }
}

private final class RenameAdapter: NSObject {
    weak var delegate: (any UINavigationItemRenameDelegate)?

    init(_ delegate: any UINavigationItemRenameDelegate) { self.delegate = delegate }

    @objc(navigationItem:didEndRenamingWithTitle:)
    @MainActor func ended(_ item: UINavigationItem, _ title: String) {
        delegate?.navigationItem(item, didEndRenamingWith: title)
    }

    @objc(navigationItemShouldBeginRenaming:)
    @MainActor func mayBegin(_ item: UINavigationItem) -> Bool {
        delegate?.navigationItemShouldBeginRenaming(item) ?? false
    }

    @objc(navigationItem:willBeginRenamingWithSuggestedTitle:selectedRange:)
    @MainActor func begin(
        _ item: UINavigationItem, _ title: String, _ selected: UnsafeMutablePointer<NSRange>
    ) -> String {
        let range = Range(selected.pointee, in: title) ?? title.startIndex..<title.endIndex
        guard let delegate else { return title }
        let (chosen, chosenRange) = delegate.navigationItem(item, willBeginRenamingWith: title, selectedRange: range)
        selected.pointee = NSRange(chosenRange, in: chosen)
        return chosen
    }

    @objc(navigationItem:shouldEndRenamingWithTitle:)
    @MainActor func mayEnd(_ item: UINavigationItem, _ title: String) -> Bool {
        delegate?.navigationItem(item, shouldEndRenamingWith: title) ?? true
    }
}
