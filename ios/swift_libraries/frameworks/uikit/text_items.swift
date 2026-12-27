// Says what a pressed piece of text is, and small text and edit menu values.
//
// Used by text views with links or tags, and by edit menus.
// Uses the underlying text item, menu preview, and edit menu calls.
//
// Main parts, in order: text items, their menus, selections, edit menus, and text directions.

import Foundation
import CoreGraphics

@objc private protocol TextItemParts {
    var link: URL? { get }
    var textAttachment: NSTextAttachment? { get }
    var tagIdentifier: String? { get }
}

extension UITextItem {
    public enum Content {
        case link(URL)
        case textAttachment(NSTextAttachment)
        case tag(String)
    }

    @MainActor @preconcurrency public var content: UITextItem.Content {
        let parts = unsafeBitCast(self, to: TextItemParts.self)
        if let link = parts.link { return .link(link) }
        if let attachment = parts.textAttachment { return .textAttachment(attachment) }
        return .tag(parts.tagIdentifier ?? "")
    }
}

private func menuPreview(_ preview: UITextItem.MenuConfiguration.Preview) -> NSObject {
    let type = NSClassFromString("UITextItemMenuPreview") as! NSObject.Type
    switch preview {
    case .default:
        return (type as AnyObject).perform(Selector(("defaultPreview")))!.takeUnretainedValue() as! NSObject
    case .view(let view):
        let empty = (type as AnyObject).perform(Selector(("alloc")))!.takeUnretainedValue()
        let made = empty.perform(Selector(("initWithView:")), with: view)
        return made!.takeRetainedValue() as! NSObject
    }
}

private func bridged<Target>(_ object: NSObject) -> Target { unsafeBitCast(object as AnyObject, to: Target.self) }

extension UITextItem.MenuConfiguration {
    public enum Preview {
        case `default`
        case view(UIView)
    }

    @MainActor @preconcurrency public convenience init(
        preview: UITextItem.MenuConfiguration.Preview? = .default, menu: UIMenu
    ) {
        self.init(__preview: preview.map { bridged(menuPreview($0)) }, menu: menu)
    }
}

extension UITextView {
    @MainActor @preconcurrency public var selectedRanges: [NSRange] {
        get { [selectedRange] }
        set {
            // A phone's text view has one selection; the first range is the one shown.
            selectedRange = newValue.first ?? NSRange(location: selectedRange.location, length: 0)
        }
    }
}

extension UITextDirection {
    public static func storage(_ direction: UITextStorageDirection) -> UITextDirection {
        UITextDirection(rawValue: direction.rawValue)
    }

    public static func layout(_ direction: UITextLayoutDirection) -> UITextDirection {
        UITextDirection(rawValue: direction.rawValue)
    }
}
