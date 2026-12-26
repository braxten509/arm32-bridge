// Whether two values are the same, so that a view whose parts didn't change is not made again.
//
// Used by `nodes.swift` for whole views, and by properties and modifiers for single values.
// Uses the runtime's list of a type's fields from `properties.swift`.
//
// Bytes alone would not do: unused ones, as beside the shorter case of a choice, hold anything.
//
// Main parts, in order: `isSame`, and the comparison by kind of type.

/// The kinds of type the runtime tells apart, by the number at the start of each type.
private enum Kind: Int {
    case structure = 0x200
    case choice = 0x201
    case optional = 0x202
    case tuple = 0x301
    case existential = 0x303

    init?(_ type: Any.Type) {
        self.init(rawValue: unsafeBitCast(type, to: UnsafePointer<Int>.self).pointee)
    }
}

/// Whether both are equal, by their own test where they have one, or else part by part.
/// Objects without a test are the same only if they are one.
func isSame<Value>(_ first: Value, _ second: Value) -> Bool {
    return withUnsafePointer(to: first) { first in
        withUnsafePointer(to: second) { second in
            isSame(Value.self, UnsafeRawPointer(first), UnsafeRawPointer(second))
        }
    }
}

private func isSame(_ type: Any.Type, _ first: UnsafeRawPointer, _ second: UnsafeRawPointer) -> Bool {
    if let equatable = type as? any Equatable.Type { return isEqual(equatable, first, second) }
    switch Kind(type) {
    case .structure, .tuple:
        return fields(of: type).allSatisfy { isSame($0.type, first + $0.offset, second + $0.offset) }
    case .choice, .optional: return isSameChoice(type, first, second)
    case .existential: return isSameChoice(type, first, second)
    case nil: return hasSameBytes(type, first, second)
    }
}

private func isEqual<Value: Equatable>(
    _ type: Value.Type, _ first: UnsafeRawPointer, _ second: UnsafeRawPointer
) -> Bool {
    return first.assumingMemoryBound(to: type).pointee == second.assumingMemoryBound(to: type).pointee
}

private func hasSameBytes(_ type: Any.Type, _ first: UnsafeRawPointer, _ second: UnsafeRawPointer) -> Bool {
    func size<Value>(_ type: Value.Type) -> Int { return MemoryLayout<Value>.size }
    let count = _openExistential(type, do: size)
    return UnsafeRawBufferPointer(start: first, count: count)
        .elementsEqual(UnsafeRawBufferPointer(start: second, count: count))
}

/// Compares two choices, or two values whose type is only known now, by what they hold.
private func isSameChoice(_ type: Any.Type, _ first: UnsafeRawPointer, _ second: UnsafeRawPointer) -> Bool {
    func value<Value>(_ type: Value.Type) -> (Any, Any) {
        return (first.assumingMemoryBound(to: type).pointee, second.assumingMemoryBound(to: type).pointee)
    }
    let (first, second) = _openExistential(type, do: value)
    let (one, other) = (Mirror(reflecting: first), Mirror(reflecting: second))
    guard one.subjectType == other.subjectType else { return false }
    guard one.displayStyle == .enum || one.displayStyle == .optional else { return isSameHeld(first, second) }
    guard one.children.count == other.children.count, one.children.first?.label == other.children.first?.label
    else { return false }
    guard let held = one.children.first?.value, let otherHeld = other.children.first?.value else {
        // Cases that hold nothing differ only by their names.
        return one.displayStyle == .optional || "\(first)" == "\(second)"
    }
    return isSameHeld(held, otherHeld)
}

private func isSameHeld(_ first: Any, _ second: Any) -> Bool {
    func compare<Value>(_ first: Value) -> Bool {
        guard let second = second as? Value else { return false }
        return isSame(first, second)
    }
    return _openExistential(first, do: compare)
}
