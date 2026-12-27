// The stored fields of a type, used to find the attributes that an attribute scope lists.
//
// Used by: `AttributeScope` (the open source file asks for `Type(scope).fields`).
// Uses: Swift's own reflection calls, the ones behind `Mirror`.
// Main parts, in order: what the calls report about a field, the calls, and `Type`.

/// What the runtime says about one field, laid out as it expects.
private struct FieldReport {
    var name: UnsafePointer<CChar>?
    var release: (@convention(c) (UnsafePointer<CChar>?) -> Void)?
    var isStrong = false
    var isVariable = false
}

@_silgen_name("swift_reflectionMirror_recursiveCount")
private func fieldCount(_ type: Any.Type) -> Int
@_silgen_name("swift_reflectionMirror_recursiveChildMetadata")
private func fieldType(_ type: Any.Type, index: Int, report: UnsafeMutablePointer<FieldReport>) -> Any.Type

/// A type that can be compared, kept in a table and asked for its fields.
internal struct Type: Hashable, Sendable {
    let swiftType: Any.Type

    init(_ type: Any.Type) { swiftType = type }

    static func == (first: Type, second: Type) -> Bool { first.swiftType == second.swiftType }

    func hash(into hasher: inout Hasher) { hasher.combine(ObjectIdentifier(swiftType)) }

    /// The types of the stored fields, in order.
    var fields: [(offset: Int, type: Type)] {
        (0..<fieldCount(swiftType)).map { index in
            var report = FieldReport()
            let found = fieldType(swiftType, index: index, report: &report)
            report.release?(report.name)
            return (index, Type(found))
        }
    }
}
