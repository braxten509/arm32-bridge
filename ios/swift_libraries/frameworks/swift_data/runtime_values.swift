// The stored parts of a value as the Swift runtime has them.
//
// Used by value_conversion.swift, enum_cases.swift and model_storage.swift.
// Uses the runtime calls behind `Mirror`, so that a type that shows a mirror of its own is still read as it is.
//
// Main parts, in order: the runtime's calls, then the children of a value and of one of its classes.

import Foundation

private typealias NameRelease = @convention(c) (UnsafePointer<CChar>?) -> Void

@_silgen_name("swift_reflectionMirror_count")
private func childCount<Value>(_ value: Value, type: Any.Type) -> Int

@_silgen_name("swift_reflectionMirror_subscript")
private func child<Value>(
    of value: Value, type: Any.Type, index: Int, outName: UnsafeMutablePointer<UnsafePointer<CChar>?>,
    outFreeFunc: UnsafeMutablePointer<NameRelease?>
) -> Any

@_silgen_name("swift_EnumCaseName")
private func caseName<Value>(_ value: Value) -> UnsafePointer<CChar>?

enum RuntimeValues {
    /// A struct's fields, a tuple's elements, a class's own fields, or the one payload of an enum's case.
    static func children(of value: Any, inClass type: AnyClass? = nil) -> [(label: String, value: Any)] {
        func read<Value>(_ value: Value) -> [(label: String, value: Any)] {
            let kind: Any.Type = type ?? Swift.type(of: value as Any)
            return (0..<childCount(value, type: kind)).map { index in
                var name: UnsafePointer<CChar>?
                var release: NameRelease?
                let found = child(of: value, type: kind, index: index, outName: &name, outFreeFunc: &release)
                let label = name.map { String(cString: $0) } ?? ""
                release?(name)
                return (label, found)
            }
        }
        return _openExistential(value, do: read)
    }

    /// The name of the case an enum's value is.
    static func enumCase(of value: Any) -> String? {
        func read<Value>(_ value: Value) -> String? {
            caseName(value).map { String(cString: $0) }
        }
        return _openExistential(value, do: read)
    }
}
