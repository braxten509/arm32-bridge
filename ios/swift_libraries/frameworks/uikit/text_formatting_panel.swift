// Connects the formatting panel to a Swift delegate and keeps what the panel should show.
//
// Used by text editors that show the system's formatting panel.
// Uses the panel's Objective-C calls, answered by an adapter that turns changes into Swift values.
//
// Main parts, in order: the delegate, its adapter, the change values, and the panel's properties.

import Foundation
import ObjectiveC

extension UITextFormattingViewController {
    @MainActor @preconcurrency public protocol Delegate: AnyObject {
        func textFormattingViewController(
            _ viewController: UITextFormattingViewController,
            didChangeValue changeValue: UITextFormattingViewController.ChangeValue)
        func textFormattingViewController(
            _ viewController: UITextFormattingViewController,
            shouldPresentFontPicker fontPicker: UIFontPickerViewController) -> Bool
        func textFormattingViewController(
            _ viewController: UITextFormattingViewController,
            shouldPresentColorPicker colorPicker: UIColorPickerViewController) -> Bool
        func textFormattingDidFinish(_ viewController: UITextFormattingViewController)
        func _disabledComponentsForTextFormattingViewController(
            _ viewController: UITextFormattingViewController) -> Set<UITextFormattingViewController.ComponentKey>
        func _didFinishFontPickingForTextFormattingViewController(_ viewController: UITextFormattingViewController)
        func _didFinishColorPickingForTextFormattingViewController(_ viewController: UITextFormattingViewController)
    }
}

extension UITextFormattingViewController.Delegate {
    public func textFormattingViewController(
        _ viewController: UITextFormattingViewController, shouldPresentFontPicker fontPicker: UIFontPickerViewController
    ) -> Bool {
        true
    }

    public func textFormattingViewController(
        _ viewController: UITextFormattingViewController,
        shouldPresentColorPicker colorPicker: UIColorPickerViewController
    ) -> Bool {
        true
    }

    public func textFormattingDidFinish(_ viewController: UITextFormattingViewController) {}

    public func _disabledComponentsForTextFormattingViewController(
        _ viewController: UITextFormattingViewController
    ) -> Set<UITextFormattingViewController.ComponentKey> {
        []
    }

    public func _didFinishFontPickingForTextFormattingViewController(
        _ viewController: UITextFormattingViewController
    ) {}

    public func _didFinishColorPickingForTextFormattingViewController(
        _ viewController: UITextFormattingViewController
    ) {}
}

@objc private protocol FormattingChange {
    var changeType: String { get }
    var textAlignment: String? { get }
    var color: UIColor? { get }
    var textList: String? { get }
    var highlight: String? { get }
    var font: UIFont? { get }
    var formattingStyleKey: String? { get }
    var numberValue: NSNumber? { get }
}

private func changeValue(_ change: AnyObject) -> UITextFormattingViewController.ChangeValue {
    let values = unsafeBitCast(change, to: FormattingChange.self)
    let prefix = "UITextFormattingViewController"
    var type = values.changeType
    if type.hasPrefix(prefix) { type.removeFirst(prefix.count) }
    let number = values.numberValue?.doubleValue ?? 0
    switch type {
    case "SetBoldChange": return .bold(true)
    case "RemoveBoldChange": return .bold(false)
    case "SetItalicChange": return .italic(true)
    case "RemoveItalicChange": return .italic(false)
    case "SetUnderlineChange": return .underline(true)
    case "RemoveUnderlineChange": return .underline(false)
    case "SetStrikethroughChange": return .strikethrough(true)
    case "RemoveStrikethroughChange": return .strikethrough(false)
    case "FontChange": return values.font.map { .font($0) } ?? .undefined
    case "FontSizeChange": return .fontSize(number)
    case "IncreaseFontSizeChange": return .increaseFontSize
    case "DecreaseFontSizeChange": return .decreaseFontSize
    case "TextColorChange": return values.color.map { .textColor($0) } ?? .undefined
    case "TextListChange": return .textList(values.textList.map { .init(rawValue: $0) })
    case "TextAlignmentChange":
        return values.textAlignment.map { .textAlignment(.init(rawValue: $0)) } ?? .undefined
    case "LineHeightPointSizeChange": return .lineHeightPointSize(number)
    case "IncreaseIndentationChange": return .increaseIndentation
    case "DecreaseIndentationChange": return .decreaseIndentation
    case "HighlightChange": return .highlight(values.highlight.map { .init(rawValue: $0) })
    case "FormattingStyleChange": return values.formattingStyleKey.map { .formattingStyle($0) } ?? .undefined
    default: return .undefined
    }
}

private final class FormattingAdapter: NSObject {
    weak var delegate: (any UITextFormattingViewController.Delegate)?

    @objc(textFormattingViewController:didChangeValue:)
    @MainActor func changed(_ panel: UITextFormattingViewController, _ change: AnyObject) {
        delegate?.textFormattingViewController(panel, didChangeValue: changeValue(change))
    }

    @objc(textFormattingViewController:shouldPresentFontPicker:)
    @MainActor func mayPickFont(_ panel: UITextFormattingViewController, _ picker: UIFontPickerViewController) -> Bool {
        delegate?.textFormattingViewController(panel, shouldPresentFontPicker: picker) ?? true
    }

    @objc(textFormattingViewController:shouldPresentColorPicker:)
    @MainActor func mayPickColor(
        _ panel: UITextFormattingViewController, _ picker: UIColorPickerViewController
    ) -> Bool {
        delegate?.textFormattingViewController(panel, shouldPresentColorPicker: picker) ?? true
    }

    @objc(textFormattingDidFinish:)
    @MainActor func finished(_ panel: UITextFormattingViewController) {
        delegate?.textFormattingDidFinish(panel)
    }
}

private final class DescriptorBox {
    let descriptor: UITextFormattingViewController.FormattingDescriptor
    init(_ descriptor: UITextFormattingViewController.FormattingDescriptor) { self.descriptor = descriptor }
}

private var adapterKey: UInt8 = 0
private var descriptorKey: UInt8 = 0

extension UITextFormattingViewController {
    private var adapter: FormattingAdapter {
        if let adapter = objc_getAssociatedObject(self, &adapterKey) as? FormattingAdapter { return adapter }
        let adapter = FormattingAdapter()
        objc_setAssociatedObject(self, &adapterKey, adapter, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        return adapter
    }

    @MainActor @preconcurrency public weak var delegate: (any UITextFormattingViewController.Delegate)? {
        get { adapter.delegate }
        set {
            adapter.delegate = newValue
            let selector = Selector(("setDelegate:"))
            if responds(to: selector) { _ = perform(selector, with: newValue == nil ? nil : adapter) }
        }
    }

    @MainActor @preconcurrency public var formattingDescriptor: UITextFormattingViewController.FormattingDescriptor? {
        get { (objc_getAssociatedObject(self, &descriptorKey) as? DescriptorBox)?.descriptor }
        set {
            objc_setAssociatedObject(
                self, &descriptorKey, newValue.map { DescriptorBox($0) }, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        }
    }
}
