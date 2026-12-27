// What a tab sidebar row stands for, and scrolling the sidebar.
//
// Used by apps that describe a tab bar which turns into a sidebar on wide screens.
// Uses UIKit's tab, action and sidebar classes.
//
// Main parts, in order: scroll places, row content, and the request for a row.

import Foundation

extension UITabBarController.Sidebar {
    public enum ScrollTarget {
        case header
        case footer
        case tab(UITab)
    }

    @MainActor @preconcurrency public func scroll(to target: UITabBarController.Sidebar.ScrollTarget, animated: Bool) {
        // A phone shows the tab bar and never the sidebar, so there is nothing to scroll.
    }
}

extension UITabSidebarItem {
    public enum Content {
        case tab(UITab)
        case action(UIAction)
    }

    @MainActor @preconcurrency public var content: UITabSidebarItem.Content {
        sidebarContent(of: self)
    }
}

extension UITabSidebarItem.Request {
    @MainActor @preconcurrency public var content: UITabSidebarItem.Content {
        sidebarContent(of: self)
    }
}

@objc private protocol TabSidebarSource {
    @objc var tab: UITab? { get }
    @objc var action: UIAction? { get }
}

@MainActor private func sidebarContent(of source: NSObject) -> UITabSidebarItem.Content {
    let row = unsafeBitCast(source as AnyObject, to: TabSidebarSource.self)
    if let action = row.action { return .action(action) }
    return .tab(row.tab!)
}
