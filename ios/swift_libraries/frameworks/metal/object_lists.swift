// Turns Swift arrays and ranges into the C forms that Metal's calls take.
//
// Used by the array methods of this folder.
// Uses the objects' own addresses; the arrays keep them alive during the call.
//
// Main parts, in order: lists of objects and lists of numbers.

@_exported import Metal
import Foundation

/// Hands over a C array of object addresses, one entry per element, nil where the element is nil.
func withObjectList<Element, Result>(
    _ objects: [Element?], _ body: (UnsafePointer<UnsafeRawPointer?>) -> Result
) -> Result {
    var addresses: [UnsafeRawPointer?] = objects.map { object in
        object.map { UnsafeRawPointer(Unmanaged.passUnretained($0 as AnyObject).toOpaque()) }
    }
    // One spare entry, so that even an empty list has an address.
    addresses.append(nil)
    return withExtendedLifetime(objects) {
        addresses.withUnsafeBufferPointer { body($0.baseAddress!) }
    }
}

/// The same for a list without empty places.
func withObjectList<Element, Result>(
    _ objects: [Element], _ body: (UnsafePointer<UnsafeRawPointer?>) -> Result
) -> Result {
    let optional: [Element?] = objects.map { $0 }
    return withObjectList(optional, body)
}

/// Hands over the address of an array's numbers, also when it is empty.
func withNumberList<Element, Result>(_ values: [Element], _ body: (UnsafePointer<Element>) -> Result) -> Result {
    if values.isEmpty {
        let spare = UnsafeMutablePointer<Element>.allocate(capacity: 1)
        defer { spare.deallocate() }
        return body(UnsafePointer(spare))
    }
    return values.withUnsafeBufferPointer { body($0.baseAddress!) }
}
