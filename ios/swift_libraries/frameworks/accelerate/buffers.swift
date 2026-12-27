// Makes Swift collections available to Accelerate as contiguous buffers.
//
// Used by vector operations that read or write several values at once.
// Uses Swift's contiguous storage when the collection can expose it.
//
// Main parts, in order: buffer protocols, collection access, and standard conformances.

@_exported import Accelerate

public protocol AccelerateBuffer<Element> {
    associatedtype Element
    var count: Int { get }
    func withUnsafeBufferPointer<Result>(
        _ body: (UnsafeBufferPointer<Element>) throws -> Result
    ) rethrows -> Result
}

public protocol AccelerateMutableBuffer<Element>: AccelerateBuffer {
    mutating func withUnsafeMutableBufferPointer<Result>(
        _ body: (inout UnsafeMutableBufferPointer<Element>) throws -> Result
    ) rethrows -> Result
}

extension AccelerateBuffer where Self: Collection {
    @inlinable public func withUnsafeBufferPointer<Result>(
        _ body: (UnsafeBufferPointer<Element>) throws -> Result
    ) rethrows -> Result {
        if let result = try withContiguousStorageIfAvailable(body) { return result }
        return try Array(self).withUnsafeBufferPointer(body)
    }
}

extension AccelerateMutableBuffer where Self: MutableCollection {
    @inlinable public mutating func withUnsafeMutableBufferPointer<Result>(
        _ body: (inout UnsafeMutableBufferPointer<Element>) throws -> Result
    ) rethrows -> Result {
        if let result = try withContiguousMutableStorageIfAvailable(body) { return result }
        var copy = Array(self)
        defer {
            for (index, value) in zip(indices, copy) { self[index] = value }
        }
        return try copy.withUnsafeMutableBufferPointer(body)
    }
}

extension Array: AccelerateMutableBuffer {}
extension ContiguousArray: AccelerateMutableBuffer {}
extension ArraySlice: AccelerateMutableBuffer {}
extension UnsafeBufferPointer: AccelerateBuffer {}
extension UnsafeMutableBufferPointer: AccelerateMutableBuffer {}
extension Slice: AccelerateBuffer where Base: AccelerateBuffer {}
extension Slice: AccelerateMutableBuffer where Base: AccelerateMutableBuffer, Base: MutableCollection {}

public enum vForce {}
public enum vDSP {}
public enum vImage {}
