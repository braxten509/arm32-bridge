// Hangs a Swift value on a UIKit object.
//
// Used by the cell, button and view extensions that keep Swift values.
// Uses the Objective-C runtime's associated objects.
//
// Main parts, in order: the box, writing and reading.

import Foundation
import ObjectiveC

private final class ValueBox: NSObject {
    let value: Any

    init(_ value: Any) { self.value = value }
}

func associate(_ value: Any?, with object: AnyObject, _ key: UnsafeRawPointer) {
    objc_setAssociatedObject(object, key, value.map { ValueBox($0) }, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
}

func associatedValue<Value>(_ object: AnyObject, _ key: UnsafeRawPointer) -> Value? {
    (objc_getAssociatedObject(object, key) as? ValueBox)?.value as? Value
}
