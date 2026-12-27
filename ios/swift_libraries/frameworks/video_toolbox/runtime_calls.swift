// Asking VideoToolbox's Objective-C classes things, without depending on the Swift names they import under.
//
// Used by the frame processing files.
// Uses the Objective-C runtime.
//
// Main parts, in order: reading values, class methods, making objects.

import Foundation
@_exported import VideoToolbox

/// The object an argument-free method answers with; nothing when the object has no such method.
func toolboxObject(_ object: AnyObject, _ name: String) -> AnyObject? {
    let selector = NSSelectorFromString(name)
    guard object.responds(to: selector) else { return nil }
    return object.perform(selector)?.takeUnretainedValue()
}

func toolboxNumbers(_ object: AnyObject, _ name: String) -> [NSNumber] {
    toolboxObject(object, name) as? [NSNumber] ?? []
}

/// A class method's code, typed as the caller says; nothing when the class lacks it.
func toolboxClassMethod<Function>(
    _ type: AnyClass, _ name: String, as function: Function.Type
) -> (Function, Selector)? {
    let selector = NSSelectorFromString(name)
    guard let found = class_getClassMethod(type, selector) else { return nil }
    return (unsafeBitCast(method_getImplementation(found), to: Function.self), selector)
}

/// Makes an object with an initializer that may answer nothing.
func toolboxMake<Function>(
    _ type: AnyClass, _ name: String, as function: Function.Type,
    _ call: (Function, AnyObject, Selector) -> Unmanaged<AnyObject>?
) -> AnyObject? {
    let selector = NSSelectorFromString(name)
    guard let found = class_getInstanceMethod(type, selector),
        let blank = (type as AnyObject).perform(NSSelectorFromString("alloc"))
    else { return nil }
    let make = unsafeBitCast(method_getImplementation(found), to: Function.self)
    return call(make, blank.takeUnretainedValue(), selector)?.takeRetainedValue()
}
