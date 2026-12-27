// Hands a list cell's accessories to UIKit's own list cell, which places them and takes the taps.
//
// Used by collection view list cells.
// Uses the accessory values and UIKit's Objective-C accessory objects.
//
// Main parts, in order: the cell's accessories, the object for each, then opening and closing a group.

import Foundation
import ObjectiveC

private var accessoriesKey: UInt8 = 0

extension UICollectionViewListCell {
    @MainActor @preconcurrency public var accessories: [UICellAccessory] {
        get { associatedValue(self, &accessoriesKey) ?? [] }
        set {
            precondition(
                Set(newValue.map(\.accessoryType)).count == newValue.count,
                "A list cell takes each kind of accessory once.")
            associate(newValue, with: self, &accessoriesKey)
            let objects = newValue.map { $0.nativeObject(among: newValue, for: self) }
            _ = perform(NSSelectorFromString("setAccessories:"), with: objects as NSArray)
        }
    }

    // Asks the diffable data source behind the list to open or close this row's group.
    fileprivate func toggleOutline() {
        var parent = superview
        while let view = parent, !(view is UICollectionView) { parent = view.superview }
        guard let list = parent as? UICollectionView, let path = list.indexPath(for: self),
            let source = list.dataSource as? any OutlineToggling
        else { return }
        source.toggleOutline(at: path)
    }
}

@MainActor protocol OutlineToggling: AnyObject {
    func toggleOutline(at indexPath: IndexPath)
}

private typealias NativeAction = @convention(block) @MainActor () -> Void
private typealias NativeMenuAction = @convention(block) (UIMenu) -> Void
private typealias NativePosition = @convention(block) (NSArray) -> Int

extension UICellAccessory {
    /// UIKit's object with the same settings. `all` are the accessories set with it, which its position may ask for.
    @MainActor fileprivate func nativeObject(
        among all: [UICellAccessory], for cell: UICollectionViewListCell
    ) -> NSObject {
        let object = makeUIKitObject(nativeClassName)
        setIfTaken(object, "displayedState", displayed.ordinal)
        setIfTaken(object, "hidden", isHidden)
        setIfTaken(object, "reservedLayoutWidth", width.nativeWidth)
        setIfTaken(object, "tintColor", tintColor)
        setIfTaken(object, "backgroundColor", backgroundColor)
        if let action {
            let tapped: NativeAction = { action() }
            setIfTaken(object, "actionHandler", tapped)
        }
        switch accessoryType {
        case .customView(let view):
            object.setValue(view, forKey: "customView")
            object.setValue(leading ? 0 : 1, forKey: "placement")
            object.setValue(fixedSize, forKey: "maintainsFixedSize")
            if let position {
                let block: NativePosition = { others in
                    position(others.compactMap { other in all.first { $0.stands(for: other) } })
                }
                object.setValue(block, forKey: "position")
            }
        case .label:
            object.setValue(text, forKey: "text")
            object.setValue(font, forKey: "font")
            object.setValue(scalesFont, forKey: "adjustsFontForContentSizeCategory")
        case .popUpMenu:
            object.setValue(menu, forKey: "menu")
            if let menuChanged {
                let changed: NativeMenuAction = { menu in menuChanged(menu) }
                object.setValue(changed, forKey: "selectedElementDidChangeHandler")
            }
        case .outlineDisclosure:
            object.setValue(outlineStyle.ordinal, forKey: "style")
            if action == nil {
                let tapped: NativeAction = { [weak cell] in cell?.toggleOutline() }
                object.setValue(tapped, forKey: "actionHandler")
            }
        case .reorder:
            object.setValue(showsSeparator, forKey: "showsVerticalSeparator")
        default:
            break
        }
        return object
    }

    private var nativeClassName: String {
        switch accessoryType {
        case .disclosureIndicator: return "UICellAccessoryDisclosureIndicator"
        case .outlineDisclosure: return "UICellAccessoryOutlineDisclosure"
        case .checkmark: return "UICellAccessoryCheckmark"
        case .delete: return "UICellAccessoryDelete"
        case .insert: return "UICellAccessoryInsert"
        case .reorder: return "UICellAccessoryReorder"
        case .multiselect: return "UICellAccessoryMultiselect"
        case .label: return "UICellAccessoryLabel"
        case .customView: return "UICellAccessoryCustomView"
        case .detail: return "UICellAccessoryDetail"
        case .popUpMenu: return "UICellAccessoryPopUpMenu"
        }
    }

    /// Whether one of UIKit's objects, which are copies, was made from this accessory.
    private func stands(for object: Any) -> Bool {
        guard let object = object as? NSObject, let kind = NSClassFromString(nativeClassName), object.isKind(of: kind)
        else { return false }
        guard case .customView(let view) = accessoryType else { return true }
        return object.value(forKey: "customView") as? UIView === view
    }
}
