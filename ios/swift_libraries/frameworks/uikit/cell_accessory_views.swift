// Draws a list cell's accessories at its ends and runs what they do when tapped.
//
// Used by collection view list cells.
// Uses buttons, labels, stack views and the list cell's editing state.
//
// Main parts, in order: the cell's accessories, placing them, then the single views.

import Foundation
import ObjectiveC

private var accessoriesKey: UInt8 = 0
private var leadingStackKey: UInt8 = 0
private var trailingStackKey: UInt8 = 0

extension UICollectionViewListCell {
    @MainActor @preconcurrency public var accessories: [UICellAccessory] {
        get { associatedValue(self, &accessoriesKey) ?? [] }
        set {
            precondition(
                Set(newValue.map(\.accessoryType)).count == newValue.count,
                "A list cell takes each kind of accessory once.")
            associate(newValue, with: self, &accessoriesKey)
            showAccessories(newValue)
        }
    }

    private func showAccessories(_ accessories: [UICellAccessory]) {
        let editing = configurationState.isEditing
        let shown = accessories.filter { !$0.isHidden && $0.displayed.includes(editing: editing) }
        place(ordered(shown.filter(\.leading)), atLeadingEnd: true)
        place(ordered(shown.filter { !$0.leading }), atLeadingEnd: false)
    }

    // Custom views say where they go among the others; the list runs from the cell's middle outwards at the end.
    private func ordered(_ accessories: [UICellAccessory]) -> [UICellAccessory] {
        var result = accessories.filter { $0.position == nil }
        for accessory in accessories {
            guard let position = accessory.position else { continue }
            result.insert(accessory, at: max(0, min(result.count, position(result))))
        }
        return result
    }

    private func place(_ accessories: [UICellAccessory], atLeadingEnd: Bool) {
        let old = atLeadingEnd
            ? objc_getAssociatedObject(self, &leadingStackKey) as? UIView
            : objc_getAssociatedObject(self, &trailingStackKey) as? UIView
        old?.removeFromSuperview()
        guard !accessories.isEmpty else { return }
        let stack = UIStackView(arrangedSubviews: accessories.map { view($0) })
        stack.axis = .horizontal
        stack.alignment = .center
        stack.spacing = 8
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        let side = atLeadingEnd
            ? stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 16)
            : stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -16)
        NSLayoutConstraint.activate([side, stack.centerYAnchor.constraint(equalTo: centerYAnchor)])
        if atLeadingEnd {
            objc_setAssociatedObject(self, &leadingStackKey, stack, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        } else {
            objc_setAssociatedObject(self, &trailingStackKey, stack, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        }
    }

    private func view(_ accessory: UICellAccessory) -> UIView {
        let made: UIView
        switch accessory.accessoryType {
        case .customView(let custom):
            made = custom
            custom.translatesAutoresizingMaskIntoConstraints = false
            if custom.frame.width > 0, custom.frame.height > 0 {
                custom.widthAnchor.constraint(equalToConstant: custom.frame.width).isActive = true
                custom.heightAnchor.constraint(equalToConstant: custom.frame.height).isActive = true
            }
        case .label:
            let label = UILabel()
            label.text = accessory.text
            label.font = accessory.font
            label.adjustsFontForContentSizeCategory = accessory.scalesFont
            label.textColor = accessory.tintColor ?? .secondaryLabel
            made = label
        case .popUpMenu:
            let button = symbolButton("chevron.up.chevron.down", tint: accessory.tintColor)
            button.menu = accessory.menu
            button.showsMenuAsPrimaryAction = true
            button.changesSelectionAsPrimaryAction = true
            if let menu = accessory.menu, let changed = accessory.menuChanged {
                button.addAction(
                    UIAction { [weak button] _ in changed(button?.menu ?? menu) }, for: .menuActionTriggered)
            }
            made = button
        case .outlineDisclosure:
            let button = symbolButton("chevron.right", tint: accessory.tintColor)
            if let action = accessory.action {
                button.addAction(UIAction { _ in action() }, for: .touchUpInside)
            } else {
                button.addAction(UIAction { [weak self] _ in self?.toggleOutline() }, for: .touchUpInside)
            }
            made = button
        default:
            let button = symbolButton(symbolName(accessory.accessoryType), tint: accessory.tintColor ?? tint(accessory))
            button.backgroundColor = accessory.backgroundColor
            if let action = accessory.action {
                button.addAction(UIAction { _ in action() }, for: .touchUpInside)
            } else {
                button.isUserInteractionEnabled = false
            }
            made = button
        }
        if let color = accessory.tintColor { made.tintColor = color }
        if case .custom(let width) = accessory.width {
            made.widthAnchor.constraint(greaterThanOrEqualToConstant: width).isActive = true
        }
        return made
    }

    private func symbolButton(_ name: String, tint: UIColor?) -> UIButton {
        let button = UIButton(type: .system)
        button.setImage(UIImage(systemName: name), for: .normal)
        if let tint { button.tintColor = tint }
        return button
    }

    private func symbolName(_ type: UICellAccessory.AccessoryType) -> String {
        switch type {
        case .disclosureIndicator: return "chevron.right"
        case .checkmark: return "checkmark"
        case .delete: return "minus.circle.fill"
        case .insert: return "plus.circle.fill"
        case .reorder: return "line.3.horizontal"
        case .multiselect: return isSelected ? "checkmark.circle.fill" : "circle"
        case .detail: return "info.circle"
        default: return "chevron.right"
        }
    }

    private func tint(_ accessory: UICellAccessory) -> UIColor? {
        switch accessory.accessoryType {
        case .disclosureIndicator, .reorder: return .tertiaryLabel
        case .delete: return .systemRed
        case .insert: return .systemGreen
        default: return nil
        }
    }

    // Asks the diffable data source behind the list to open or close this row's group.
    private func toggleOutline() {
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
