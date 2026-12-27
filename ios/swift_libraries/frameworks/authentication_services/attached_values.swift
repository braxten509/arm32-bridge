// Swift values kept alongside an Objective-C object for as long as it lives.
//
// Used by the passkey properties and web browser requests of this folder.
// Uses the Objective-C runtime's associated objects.
//
// Main parts, in order: the key for one kind of value, reading and writing.

import ObjectiveC

struct AttachedValue<Value>: Sendable {
    private final class Box {
        let value: Value

        init(_ value: Value) {
            self.value = value
        }
    }

    nonisolated(unsafe) private let address: UnsafeMutableRawPointer

    init() {
        address = .allocate(byteCount: 1, alignment: 1)
    }

    func read(from owner: Any) -> Value? {
        (objc_getAssociatedObject(owner, address) as? Box)?.value
    }

    func write(_ value: Value?, to owner: Any) {
        objc_setAssociatedObject(owner, address, value.map(Box.init), .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
    }
}
