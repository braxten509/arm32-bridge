// UIKit's own plain makers of menu parts, called by their Objective-C names.
//
// Used by the initializers in `menus.swift` and `menu_picture_choices.swift`.
// Swift hides these makers, and an initializer that leaves out what has a default would only call itself.
//
// Main parts, in order: taking a made object as one's own, actions, menus, commands, and commands with keys.

import Foundation
import ObjectiveC

/// Lets a convenience initializer give back an object that a class maker made (only a protocol that
/// isn't bound to classes may set `self`).
protocol MadeByMaker {}

extension MadeByMaker {
    init(made object: NSObject) { self = object as! Self }
}

extension UIMenuElement: MadeByMaker {}

func plainAction(
    _ title: String, _ image: UIImage?, _ identifier: UIAction.Identifier?, _ handler: @escaping UIActionHandler
) -> NSObject {
    typealias Handler = @convention(block) (UIAction) -> Void
    typealias Call = @convention(c) (AnyClass, Selector, NSString, UIImage?, NSString?, Handler) ->
        Unmanaged<NSObject>
    let (objectClass, selector, code) = nativeMaker("UIAction", "actionWithTitle:image:identifier:handler:")
    let run: Handler = { action in MainActor.assumeIsolated { handler(action) } }
    return unsafeBitCast(code, to: Call.self)(
        objectClass, selector, title as NSString, image, identifier.map { $0.rawValue as NSString }, run
    ).takeUnretainedValue()
}

func plainMenu(
    _ title: String, _ image: UIImage?, _ identifier: UIMenu.Identifier?, _ options: UIMenu.Options,
    _ children: [UIMenuElement]
) -> NSObject {
    typealias Call = @convention(c) (AnyClass, Selector, NSString, UIImage?, NSString?, UInt, NSArray) ->
        Unmanaged<NSObject>
    let (objectClass, selector, code) = nativeMaker("UIMenu", "menuWithTitle:image:identifier:options:children:")
    return unsafeBitCast(code, to: Call.self)(
        objectClass, selector, title as NSString, image, identifier.map { $0.rawValue as NSString },
        options.rawValue, children as NSArray
    ).takeUnretainedValue()
}

func plainCommand(
    _ title: String, _ image: UIImage?, _ action: Selector, _ propertyList: Any?, _ alternates: [UICommandAlternate]
) -> NSObject {
    typealias Call = @convention(c) (AnyClass, Selector, NSString, UIImage?, Selector, AnyObject?, NSArray) ->
        Unmanaged<NSObject>
    let (objectClass, selector, code) = nativeMaker(
        "UICommand", "commandWithTitle:image:action:propertyList:alternates:")
    return unsafeBitCast(code, to: Call.self)(
        objectClass, selector, title as NSString, image, action, propertyList.map { $0 as AnyObject },
        alternates as NSArray
    ).takeUnretainedValue()
}

func plainKeyCommand(
    _ title: String, _ image: UIImage?, _ action: Selector, _ input: String, _ modifierFlags: UIKeyModifierFlags,
    _ propertyList: Any?, _ alternates: [UICommandAlternate]
) -> NSObject {
    typealias Call = @convention(c) (
        AnyClass, Selector, NSString, UIImage?, Selector, NSString, Int, AnyObject?, NSArray
    ) -> Unmanaged<NSObject>
    let (objectClass, selector, code) = nativeMaker(
        "UIKeyCommand", "commandWithTitle:image:action:input:modifierFlags:propertyList:alternates:")
    return unsafeBitCast(code, to: Call.self)(
        objectClass, selector, title as NSString, image, action, input as NSString, modifierFlags.rawValue,
        propertyList.map { $0 as AnyObject }, alternates as NSArray
    ).takeUnretainedValue()
}
