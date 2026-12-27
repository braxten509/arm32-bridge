// Makes Objective-C objects whose makers take numbers, colors or pictures.
//
// Used by separator and list layout configurations, calendar decorations and symbol effects.
// Uses the Objective-C runtime and typed method calls.
//
// Main parts, in order: finding classes, initializers and class makers.

import Foundation
import ObjectiveC

func nativeClass(_ name: String) -> AnyClass {
    guard let found = NSClassFromString(name) else { preconditionFailure("Missing UIKit class \(name)") }
    return found
}

/// `[[Class alloc] initWith...:number]`.
func makeNative(_ className: String, _ initializer: String, _ number: Int) -> NSObject {
    let (objectClass, allocate, code) = nativeMaker(className, "alloc")
    let selector = NSSelectorFromString(initializer)
    guard let method = class_getInstanceMethod(objectClass, selector) else {
        preconditionFailure("Missing UIKit initializer \(className).\(initializer)")
    }
    typealias Allocate = @convention(c) (AnyClass, Selector) -> UnsafeMutableRawPointer
    typealias Start = @convention(c) (UnsafeMutableRawPointer, Selector, Int) -> Unmanaged<NSObject>
    let empty = unsafeBitCast(code, to: Allocate.self)(objectClass, allocate)
    let start = unsafeBitCast(method_getImplementation(method), to: Start.self)
    return start(empty, selector, number).takeRetainedValue()
}

/// The code behind a class maker, to be cast to its own shape.
func nativeMaker(_ className: String, _ selectorName: String) -> (AnyClass, Selector, IMP) {
    let objectClass: AnyClass = nativeClass(className)
    let selector = NSSelectorFromString(selectorName)
    guard let method = class_getClassMethod(objectClass, selector) else {
        preconditionFailure("Missing UIKit maker \(className).\(selectorName)")
    }
    return (objectClass, selector, method_getImplementation(method))
}

func callMaker(_ className: String, _ selectorName: String) -> NSObject {
    let (objectClass, selector, code) = nativeMaker(className, selectorName)
    typealias Call = @convention(c) (AnyClass, Selector) -> Unmanaged<NSObject>
    return unsafeBitCast(code, to: Call.self)(objectClass, selector).takeUnretainedValue()
}
