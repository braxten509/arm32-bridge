// Holds the small graph values passed to SwiftUI.
//
// Used by views that project a stored field or pass a value to a list builder.
// Uses byte distances for stored fields and retains values used by attributes.
//
// Main parts, in order: stored field offsets and attributes.

@frozen
public struct PointerOffset<Root, Value> {
    public let byteOffset: Int

    public init(byteOffset: Int) { self.byteOffset = byteOffset }

    public init(_ keyPath: KeyPath<Root, Value>) {
        guard let offset = MemoryLayout<Root>.offset(of: keyPath) else {
            preconditionFailure("A pointer offset requires a stored field")
        }
        self.init(byteOffset: offset)
    }

    public func read(from root: inout Root) -> Value {
        return withUnsafePointer(to: &root) {
            (UnsafeRawPointer($0) + byteOffset).assumingMemoryBound(to: Value.self).pointee
        }
    }
}

public struct Attribute<Value> {
    private let read: () -> Value

    public init(value: Value) { self.init(read: { value }) }
    public init(read: @escaping () -> Value) { self.read = read }
    public var value: Value { return read() }
}
