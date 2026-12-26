// Telling a screen reader that something happened, such as "the screen changed".
//
// Used by games and by our SwiftUI.
// Uses `UIAccessibilityPostNotification`, which does the work.
//
// Main parts, in order: the four kinds of news, and how they are posted.

import CoreFoundation
import Foundation

@_silgen_name("UIAccessibilityPostNotification")
private func postNotification(_ notification: UInt32, _ argument: AnyObject?)

/// The numbers `UIKit` gives the kinds of news.
private enum NewsNumber {
    static let screenChanged: UInt32 = 1000
    static let layoutChanged: UInt32 = 1001
    static let announcement: UInt32 = 1008
    static let pageScrolled: UInt32 = 1009
}

public protocol _AccessibilityNotifications {
    associatedtype _Info
    func post()
}

/// News that knows its number and what comes with it.
protocol NumberedNews {
    var number: UInt32 { get }
    var argument: AnyObject? { get }
}

extension _AccessibilityNotifications {
    public func post() {
        guard let news = self as? any NumberedNews else { return }
        postNotification(news.number, news.argument)
    }
}

public enum AccessibilityNotification {
    /// Words to say at once.
    public struct Announcement: _AccessibilityNotifications, NumberedNews {
        public typealias _Info = NSAttributedString
        let words: NSAttributedString
        var number: UInt32 { NewsNumber.announcement }
        var argument: AnyObject? { words }

        public init(_ announcement: AttributedString) { words = NSAttributedString(announcement) }
        public init(_ announcement: String) { words = NSAttributedString(string: announcement) }
        public init(_ announcement: NSAttributedString) { words = announcement }
    }

    /// Part of the screen changed; the reader goes on at the element.
    public struct LayoutChanged: _AccessibilityNotifications, NumberedNews {
        public typealias _Info = Any?
        let element: Any?
        var number: UInt32 { NewsNumber.layoutChanged }
        var argument: AnyObject? { element.map { $0 as AnyObject } }

        public init(_ element: Any? = nil) { self.element = element }
    }

    /// A whole new screen is there.
    public struct ScreenChanged: _AccessibilityNotifications, NumberedNews {
        public typealias _Info = Any?
        let element: Any?
        var number: UInt32 { NewsNumber.screenChanged }
        var argument: AnyObject? { element.map { $0 as AnyObject } }

        public init(_ element: Any? = nil) { self.element = element }
    }

    /// The page moved; the words say where it is now, such as "page 2 of 5".
    public struct PageScrolled: _AccessibilityNotifications, NumberedNews {
        public typealias _Info = NSAttributedString
        let words: NSAttributedString
        var number: UInt32 { NewsNumber.pageScrolled }
        var argument: AnyObject? { words }

        public init(_ announcement: AttributedString) { words = NSAttributedString(announcement) }
        public init(_ announcement: String) { words = NSAttributedString(string: announcement) }
        public init(_ announcement: NSAttributedString) { words = announcement }
    }
}
