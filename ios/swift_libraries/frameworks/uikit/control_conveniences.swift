// Shorter ways to use controls, storyboards, menus, and calendar marks.
//
// Used by apps that build screens in code or from storyboards.
// Uses the underlying Objective-C calls, some named here by their selectors.
//
// Main parts, in order: controls, storyboards, menu building, the main menu, and calendar marks.

import Foundation
import ObjectiveC

extension UIControl {
    @MainActor @preconcurrency public func enumerateEventHandlers(
        _ iterator: (UIAction?, (Any?, Selector)?, UIControl.Event, inout Bool) -> Void
    ) {
        withoutActuallyEscaping(iterator) { iterator in
            __enumerateEventHandlers { action, target, selector, events, stop in
                var isDone = false
                iterator(action, selector.map { (target, $0) }, events, &isDone)
                if isDone { stop.pointee = true }
            }
        }
    }
}

extension UIButton {
    @MainActor @preconcurrency public convenience init(
        type buttonType: UIButton.ButtonType = .system, primaryAction: UIAction?
    ) {
        self.init(type: buttonType)
        if let primaryAction {
            setTitle(primaryAction.title, for: .normal)
            setImage(primaryAction.image, for: .normal)
            addAction(primaryAction, for: .primaryActionTriggered)
        }
    }
}

@objc private protocol StoryboardMakers {
    @objc(instantiateInitialViewControllerWithCreator:)
    func initialController(creator: ((NSCoder) -> UIViewController?)?) -> UIViewController?
    @objc(instantiateViewControllerWithIdentifier:creator:)
    func controller(identifier: String, creator: ((NSCoder) -> UIViewController?)?) -> UIViewController
}

extension UIStoryboard {
    @MainActor @preconcurrency public func instantiateInitialViewController<ViewController>(
        creator: ((NSCoder) -> ViewController?)? = nil
    ) -> ViewController? where ViewController: UIViewController {
        let selector = Selector(("instantiateInitialViewControllerWithCreator:"))
        guard let creator, responds(to: selector) else {
            return instantiateInitialViewController() as? ViewController
        }
        let calls = unsafeBitCast(self, to: StoryboardMakers.self)
        return withoutActuallyEscaping(creator) { creator in
            calls.initialController(creator: { creator($0) }) as? ViewController
        }
    }

    @MainActor @preconcurrency public func instantiateViewController<ViewController>(
        identifier: String, creator: ((NSCoder) -> ViewController?)? = nil
    ) -> ViewController where ViewController: UIViewController {
        let selector = Selector(("instantiateViewControllerWithIdentifier:creator:"))
        guard let creator, responds(to: selector) else {
            return instantiateViewController(withIdentifier: identifier) as! ViewController
        }
        let calls = unsafeBitCast(self, to: StoryboardMakers.self)
        return withoutActuallyEscaping(creator) { creator in
            calls.controller(identifier: identifier, creator: { creator($0) }) as! ViewController
        }
    }
}

@objc private protocol CommandMenus {
    @objc(commandForAction:propertyList:)
    func command(action: Selector, propertyList: Any?) -> UICommand?
    @objc(replaceCommandForAction:propertyList:withElements:)
    func replace(action: Selector, propertyList: Any?, elements: [UIMenuElement])
    @objc(removeCommandForAction:propertyList:)
    func remove(action: Selector, propertyList: Any?)
    @objc(insertElements:beforeCommandForAction:propertyList:)
    func insert(elements: [UIMenuElement], before: Selector, propertyList: Any?)
    @objc(insertElements:afterCommandForAction:propertyList:)
    func insert(elements: [UIMenuElement], after: Selector, propertyList: Any?)
}

extension UIMenuBuilder {
    private var commandMenus: CommandMenus { unsafeBitCast(self as AnyObject, to: CommandMenus.self) }

    @MainActor @preconcurrency public func command(for action: Selector, propertyList: Any? = nil) -> UICommand? {
        commandMenus.command(action: action, propertyList: propertyList)
    }

    @MainActor @preconcurrency public func replace(
        command replacedAction: Selector, propertyList replacedPropertyList: Any? = nil,
        with replacementElements: [UIMenuElement]
    ) {
        commandMenus.replace(
            action: replacedAction, propertyList: replacedPropertyList, elements: replacementElements)
    }

    @MainActor @preconcurrency public func remove(
        command removedAction: Selector, propertyList removedPropertyList: Any? = nil
    ) {
        commandMenus.remove(action: removedAction, propertyList: removedPropertyList)
    }

    @MainActor @preconcurrency public func insertElements(
        _ insertedElements: [UIMenuElement], beforeCommand siblingAction: Selector,
        propertyList siblingPropertyList: Any? = nil
    ) {
        commandMenus.insert(elements: insertedElements, before: siblingAction, propertyList: siblingPropertyList)
    }

    @MainActor @preconcurrency public func insertElements(
        _ insertedElements: [UIMenuElement], afterCommand siblingAction: Selector,
        propertyList siblingPropertyList: Any? = nil
    ) {
        commandMenus.insert(elements: insertedElements, after: siblingAction, propertyList: siblingPropertyList)
    }
}

private final class MenuBuildHandler {
    let build: (any UIMenuBuilder) -> Void
    init(_ build: @escaping (any UIMenuBuilder) -> Void) { self.build = build }
}

private var buildKey: UInt8 = 0

extension UIMainMenuSystem {
    @MainActor @preconcurrency public func setBuildConfiguration(
        _ configuration: UIMainMenuSystem.Configuration, buildHandler: ((any UIMenuBuilder) -> Void)? = nil
    ) {
        // A phone draws no main menu; the handler is kept for a menu that a keyboard asks for.
        objc_setAssociatedObject(
            self, &buildKey, buildHandler.map { MenuBuildHandler($0) }, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
    }
}
