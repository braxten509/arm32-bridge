// The cases of an enum and what each one holds, so that an enum can have a column for each case.
//
// Used by value_kinds.swift for an enum's columns and by value_conversion.swift to take a value apart.
// Uses the type metadata that Swift's ABI documents, the runtime's lookup of a type by its mangled name and
// runtime_values.swift.
//
// Main parts, in order: reading the cases, checking what is read, the values of a payload, and the case a value is.

import Foundation

@_silgen_name("swift_getTypeByMangledNameInContext")
private func typeByMangledName(
    _ name: UnsafeRawPointer, _ length: UInt, _ context: UnsafeRawPointer?, _ arguments: UnsafeRawPointer?
) -> Any.Type?

struct EnumCase {
    let name: String
    /// What the case holds, or nil for a bare one; a tuple when it holds several values or a named one.
    let payload: Any.Type?
}

enum EnumCases {
    private static let tupleKind = 0x301
    /// What a type's description of an enum says it is, and the two kinds of field lists an enum has.
    private static let enumDescriptor: UInt32 = 18
    private static let enumFields: Set<UInt16> = [2, 3]
    private static let recordSize = 12
    /// More than any app's own type has; anything beyond is not what it was taken for.
    private static let mostCases = 1024
    private static let longestName = 4096

    /// All cases, or nil when the type is no enum or a case can't be read.
    static func of(_ type: Any.Type) -> [EnumCase]? {
        guard TypeFields.isEnum(type) else { return nil }
        let word = MemoryLayout<Int>.size
        let metadata = unsafeBitCast(type, to: UnsafeRawPointer.self)
        // The metadata's second word is the type's description.
        guard let context = metadata.load(fromByteOffset: word, as: UnsafeRawPointer?.self),
              context.load(as: UInt32.self) & 0x1F == enumDescriptor,
              // Its fifth word leads to the fields; the two after it count the cases with and without values.
              let fields = follow(context + 16),
              enumFields.contains(fields.load(fromByteOffset: 8, as: UInt16.self)),
              Int(fields.load(fromByteOffset: 10, as: UInt16.self)) == recordSize
        else { return nil }
        let count = Int(fields.load(fromByteOffset: 12, as: UInt32.self))
        let holding = Int(context.load(fromByteOffset: 20, as: UInt32.self) & 0x00FF_FFFF)
        let bare = Int(context.load(fromByteOffset: 24, as: UInt32.self))
        guard count == holding + bare, count <= mostCases else { return nil }
        var cases: [EnumCase] = []
        for index in 0..<count {
            let record = fields + 16 + index * recordSize
            // A case that holds its values through a reference is left to be coded whole.
            if record.load(as: UInt32.self) & 1 != 0 { return nil }
            guard let name = follow(record + 8) else { return nil }
            var payload: Any.Type?
            if let mangled = follow(record + 4) {
                guard let length = length(of: mangled) else { return nil }
                payload = typeByMangledName(mangled, UInt(length), context, metadata + 2 * word)
                if payload == nil { return nil }
            }
            cases.append(EnumCase(name: String(cString: name.assumingMemoryBound(to: CChar.self)), payload: payload))
        }
        return cases
    }

    /// The address a relative pointer leads to.
    private static func follow(_ place: UnsafeRawPointer) -> UnsafeRawPointer? {
        let offset = place.load(as: Int32.self)
        return offset == 0 ? nil : place + Int(offset)
    }

    /// A mangled name ends with a zero byte, but holds references whose own bytes may be zero.
    private static func length(of name: UnsafeRawPointer) -> Int? {
        var length = 0
        while length < longestName {
            switch name.load(fromByteOffset: length, as: UInt8.self) {
            case 0: return length
            case 0x01...0x17: length += 5
            case 0x18...0x1F: length += 1 + MemoryLayout<Int>.size
            default: length += 1
            }
        }
        return nil
    }

    private static func isTuple(_ type: Any.Type) -> Bool {
        unsafeBitCast(type, to: UnsafeRawPointer.self).load(as: Int.self) == tupleKind
    }

    /// The values of a payload by the names `Codable` gives them: a label, or `_0`, `_1` and so on.
    static func values(of payload: Any.Type) -> [(name: String, type: Any.Type)] {
        if !isTuple(payload) { return [("_0", payload)] }
        let word = MemoryLayout<Int>.size
        let metadata = unsafeBitCast(payload, to: UnsafeRawPointer.self)
        let count = metadata.load(fromByteOffset: word, as: Int.self)
        if count > mostCases { return [] }
        let labels = metadata.load(fromByteOffset: 2 * word, as: UnsafePointer<CChar>?.self)
        let names = labels.map { String(cString: $0).split(separator: " ", omittingEmptySubsequences: false) } ?? []
        return (0..<count).map { index in
            let type = metadata.load(fromByteOffset: (3 + 2 * index) * word, as: Any.Type.self)
            let label = index < names.count ? String(names[index]) : ""
            return (label.isEmpty ? "_\(index)" : label, type)
        }
    }

    /// What a value holds if it is of the case `name`: its payload, or the name for a bare one, which is what
    /// Apple's stores; nil if it is another case.
    static func payload(of value: Any, case name: String) -> Any? {
        if RuntimeValues.enumCase(of: value) != name { return nil }
        return RuntimeValues.children(of: value).first?.value ?? name
    }

    /// One value of a payload, by the name `values(of:)` gives it.
    static func value(named name: String, in payload: Any) -> Any? {
        guard isTuple(Swift.type(of: payload)) else { return payload }
        for (index, child) in RuntimeValues.children(of: payload).enumerated()
        where child.label == name || name == "_\(index)" {
            return child.value
        }
        return nil
    }
}
