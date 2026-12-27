// The marks and controls at the ends of a list cell.
//
// Used by games that add accessories to list cells.
// Uses the accessory settings.
//
// Main parts, in order: the accessory value, its ready-made kinds, then the menu and custom ones.

import Foundation

public struct UICellAccessory {
    public typealias ActionHandler = () -> Void
    public typealias MenuSelectedElementDidChangeHandler = (UIMenu) -> Void

    public enum AccessoryType: Hashable {
        case disclosureIndicator
        case outlineDisclosure
        case checkmark
        case delete
        case insert
        case reorder
        case multiselect
        case label
        case customView(UIView)
        case detail
        case popUpMenu
    }

    public let accessoryType: AccessoryType
    var displayed: DisplayedState
    var leading = false
    var isHidden: Bool
    var width: LayoutDimension
    var tintColor: UIColor?
    var backgroundColor: UIColor?
    var action: ActionHandler?
    var text = ""
    var font: UIFont?
    var scalesFont = false
    var menu: UIMenu?
    var menuChanged: MenuSelectedElementDidChangeHandler?
    var showsSeparator = false
    var fixedSize = false
    var position: Placement.Position?
    var outlineStyle: OutlineDisclosureOptions.Style = .automatic

    private init(
        _ accessoryType: AccessoryType, _ displayed: DisplayedState, hidden: Bool, width: LayoutDimension,
        tint: UIColor?
    ) {
        self.accessoryType = accessoryType
        self.displayed = displayed
        isHidden = hidden
        self.width = width
        tintColor = tint
    }

    public static func disclosureIndicator(
        displayed: DisplayedState = .always, options: DisclosureIndicatorOptions = DisclosureIndicatorOptions()
    ) -> UICellAccessory {
        UICellAccessory(
            .disclosureIndicator, displayed, hidden: options.isHidden, width: options.reservedLayoutWidth,
            tint: options.tintColor)
    }

    public static func detail(
        displayed: DisplayedState = .always, options: DetailOptions = DetailOptions(),
        actionHandler: ActionHandler? = nil
    ) -> UICellAccessory {
        var made = UICellAccessory(
            .detail, displayed, hidden: options.isHidden, width: options.reservedLayoutWidth, tint: options.tintColor)
        made.action = actionHandler
        return made
    }

    public static func checkmark(
        displayed: DisplayedState = .always, options: CheckmarkOptions = CheckmarkOptions()
    ) -> UICellAccessory {
        UICellAccessory(
            .checkmark, displayed, hidden: options.isHidden, width: options.reservedLayoutWidth,
            tint: options.tintColor)
    }

    public static func delete(
        displayed: DisplayedState = .whenEditing, options: DeleteOptions = DeleteOptions(),
        actionHandler: ActionHandler? = nil
    ) -> UICellAccessory {
        var made = UICellAccessory(
            .delete, displayed, hidden: options.isHidden, width: options.reservedLayoutWidth, tint: options.tintColor)
        made.leading = true
        made.backgroundColor = options.backgroundColor
        made.action = actionHandler
        return made
    }

    public static func insert(
        displayed: DisplayedState = .whenEditing, options: InsertOptions = InsertOptions(),
        actionHandler: ActionHandler? = nil
    ) -> UICellAccessory {
        var made = UICellAccessory(
            .insert, displayed, hidden: options.isHidden, width: options.reservedLayoutWidth, tint: options.tintColor)
        made.leading = true
        made.backgroundColor = options.backgroundColor
        made.action = actionHandler
        return made
    }

    public static func reorder(
        displayed: DisplayedState = .whenEditing, options: ReorderOptions = ReorderOptions()
    ) -> UICellAccessory {
        var made = UICellAccessory(
            .reorder, displayed, hidden: options.isHidden, width: options.reservedLayoutWidth,
            tint: options.tintColor)
        made.showsSeparator = options.showsVerticalSeparator
        return made
    }

    public static func multiselect(
        displayed: DisplayedState = .whenEditing, options: MultiselectOptions = MultiselectOptions()
    ) -> UICellAccessory {
        var made = UICellAccessory(
            .multiselect, displayed, hidden: options.isHidden, width: options.reservedLayoutWidth,
            tint: options.tintColor)
        made.leading = true
        made.backgroundColor = options.backgroundColor
        return made
    }

    public static func outlineDisclosure(
        displayed: DisplayedState = .always, options: OutlineDisclosureOptions = OutlineDisclosureOptions(),
        actionHandler: ActionHandler? = nil
    ) -> UICellAccessory {
        var made = UICellAccessory(
            .outlineDisclosure, displayed, hidden: options.isHidden, width: options.reservedLayoutWidth,
            tint: options.tintColor)
        made.outlineStyle = options.style
        made.action = actionHandler
        return made
    }

    public static func popUpMenu(
        _ menu: UIMenu, displayed: DisplayedState = .always, options: PopUpMenuOptions = PopUpMenuOptions(),
        selectedElementDidChangeHandler: MenuSelectedElementDidChangeHandler? = nil
    ) -> UICellAccessory {
        var made = UICellAccessory(
            .popUpMenu, displayed, hidden: options.isHidden, width: options.reservedLayoutWidth,
            tint: options.tintColor)
        made.menu = menu
        made.menuChanged = selectedElementDidChangeHandler
        return made
    }

    public static func label(
        text: String, displayed: DisplayedState = .always, options: LabelOptions = LabelOptions()
    ) -> UICellAccessory {
        var made = UICellAccessory(
            .label, displayed, hidden: options.isHidden, width: options.reservedLayoutWidth, tint: options.tintColor)
        made.text = text
        made.font = options.font
        made.scalesFont = options.adjustsFontForContentSizeCategory
        return made
    }

    public static func customView(configuration: CustomViewConfiguration) -> UICellAccessory {
        var made = UICellAccessory(
            .customView(configuration.customView), .always, hidden: configuration.isHidden,
            width: configuration.reservedLayoutWidth, tint: configuration.tintColor)
        made.fixedSize = configuration.maintainsFixedSize
        switch configuration.placement {
        case .leading(let displayed, let position):
            made.leading = true
            made.displayed = displayed
            made.position = position
        case .trailing(let displayed, let position):
            made.displayed = displayed
            made.position = position
        }
        return made
    }
}
