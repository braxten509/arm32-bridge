// How each Swift type of a property is stored: as a Core Data attribute, several of them, or a relationship.
//
// Used by model_shapes.swift, value_conversion.swift and managed_model.swift.
// Uses the Swift runtime's own description of a type's fields, and enum_cases.swift for an enum's cases.
//
// Main parts, in order: optionals and lists of models, the kinds, sorting a type into them, and a type's fields.

import Foundation

protocol OptionalType {
    static var wrappedType: Any.Type { get }
    static var emptyValue: Any { get }
}

extension Optional: OptionalType {
    static var wrappedType: Any.Type { Wrapped.self }
    static var emptyValue: Any { Optional<Wrapped>.none as Any }
}

/// A list that holds models: an array or a set of them.
protocol ModelListType {
    static var elementType: any PersistentModel.Type { get }
    static func make(_ models: [any PersistentModel]) -> Any
    var listedModels: [any PersistentModel] { get }
}

extension Array: ModelListType where Element: PersistentModel {
    static var elementType: any PersistentModel.Type { Element.self }
    static func make(_ models: [any PersistentModel]) -> Any { models.compactMap { $0 as? Element } }
    var listedModels: [any PersistentModel] { map { $0 as any PersistentModel } }
}

extension Set: ModelListType where Element: PersistentModel {
    static var elementType: any PersistentModel.Type { Element.self }
    static func make(_ models: [any PersistentModel]) -> Any { Set(models.compactMap { $0 as? Element }) }
    var listedModels: [any PersistentModel] { map { $0 as any PersistentModel } }
}

/// An array or a set, to see what it holds.
protocol PlainList {
    static var plainElement: Any.Type { get }
}

extension Array: PlainList {
    static var plainElement: Any.Type { Element.self }
}

extension Set: PlainList {
    static var plainElement: Any.Type { Element.self }
}

struct CompositeField {
    let name: String
    let type: Any.Type
    let isOptional: Bool
    let kind: ValueKind
    /// A case of an enum rather than a field of a struct.
    var isCase = false
}

indirect enum ValueKind {
    case flag
    case whole(bits: Int)
    case real(single: Bool)
    case decimal
    case text
    case date
    case bytes
    case uuid
    case address
    /// An enum with a raw value, stored as that value.
    case raw(ValueKind)
    /// A struct, or an enum without a raw value, stored as one attribute for each of its fields or cases.
    case composite([CompositeField])
    /// A case without values: its own name when it is the one (asked Apple's).
    case bare
    /// Anything else that can be coded, stored as JSON in one blob (asked Apple's).
    case coded
    case transformed(String)
    case toOne(any PersistentModel.Type)
    case toMany(any PersistentModel.Type)

    var isRelationship: Bool {
        switch self {
        case .toOne, .toMany: return true
        default: return false
        }
    }

    /// Whether a search of the store can compare it.
    var isComparable: Bool {
        switch self {
        case .flag, .whole, .real, .decimal, .text, .date, .uuid, .address, .raw: return true
        default: return false
        }
    }

    static func isSame(_ first: Any.Type, _ second: Any.Type) -> Bool {
        ObjectIdentifier(first) == ObjectIdentifier(second)
    }

    static func plain(_ type: Any.Type) -> ValueKind? {
        if isSame(type, Bool.self) { return .flag }
        if isSame(type, Int.self) || isSame(type, Int64.self) || isSame(type, UInt.self)
            || isSame(type, UInt64.self) || isSame(type, UInt32.self) {
            return .whole(bits: 64)
        }
        if isSame(type, Int32.self) || isSame(type, UInt16.self) { return .whole(bits: 32) }
        if isSame(type, Int16.self) || isSame(type, Int8.self) || isSame(type, UInt8.self) { return .whole(bits: 16) }
        if isSame(type, Double.self) || isSame(type, CGFloat.self) { return .real(single: false) }
        if isSame(type, Float.self) { return .real(single: true) }
        if isSame(type, Decimal.self) { return .decimal }
        if isSame(type, String.self) { return .text }
        if isSame(type, Date.self) { return .date }
        if isSame(type, Data.self) { return .bytes }
        if isSame(type, UUID.self) { return .uuid }
        if isSame(type, URL.self) { return .address }
        return nil
    }

    /// The type without its `Optional`, and whether it had one.
    static func unwrap(_ type: Any.Type) -> (type: Any.Type, isOptional: Bool) {
        if let optional = type as? any OptionalType.Type { return (optional.wrappedType, true) }
        return (type, false)
    }

    /// The kind of an unwrapped type.
    static func of(_ type: Any.Type, depth: Int = 0) -> ValueKind {
        if let plain = plain(type) { return plain }
        if let model = type as? any PersistentModel.Type { return .toOne(model) }
        if let list = type as? any ModelListType.Type { return .toMany(list.elementType) }
        if TypeFields.isEnum(type), let represented = type as? any RawRepresentable.Type,
           let raw = plain(rawType(represented)) {
            return .raw(raw)
        }
        // Lists and sets of plain values are archived as they are (asked Apple's).
        if let list = type as? any PlainList.Type, plain(list.plainElement) != nil { return .transformed("") }
        if depth >= 4 { return .coded }
        let fields = compositeFields(of: type, depth: depth) ?? caseFields(of: type, depth: depth)
        return fields.map { .composite($0) } ?? .coded
    }

    private static func rawType<R: RawRepresentable>(_ type: R.Type) -> Any.Type { R.RawValue.self }

    /// The fields of an app's own `Codable` struct, when all of them can be stored by themselves.
    private static func compositeFields(of type: Any.Type, depth: Int) -> [CompositeField]? {
        guard type is any Decodable.Type, type is any Encodable.Type, TypeFields.isStruct(type),
              !(type is any Sequence.Type), isAppType(type)
        else { return nil }
        return fields(TypeFields.of(type), depth: depth)
    }

    private static func isAppType(_ type: Any.Type) -> Bool {
        let module = String(reflecting: type).prefix { $0 != "." }
        return !["Swift", "Foundation", "__C", "CoreFoundation", "CoreGraphics"].contains(String(module))
    }

    /// A field for each of these, or nil when there are none or one of them leads to a model.
    private static func fields(_ found: [(name: String, type: Any.Type)], depth: Int) -> [CompositeField]? {
        if found.isEmpty { return nil }
        var fields: [CompositeField] = []
        for field in found {
            let inner = unwrap(field.type)
            let kind = of(inner.type, depth: depth + 1)
            if kind.isRelationship { return nil }
            fields.append(CompositeField(name: field.name, type: inner.type, isOptional: inner.isOptional, kind: kind))
        }
        return fields
    }

    /// An app's `Codable` enum without a raw value, as one field for each case (asked Apple's).
    private static func caseFields(of type: Any.Type, depth: Int) -> [CompositeField]? {
        guard let decodable = type as? any Decodable.Type, type is any Encodable.Type, isAppType(type),
              let cases = EnumCases.of(type), !cases.isEmpty
        else { return nil }
        // An enum with a coding of its own would not be read back from the cases' names.
        if let bare = cases.first(where: { $0.payload == nil }) {
            let record = TreeRecord(names: cases.map(\.name), values: [bare.name: TreeRecord(names: [], values: [:])])
            if (try? TreeDecoder.value(decodable, from: record)) == nil { return nil }
        }
        var found: [CompositeField] = []
        for one in cases {
            guard let payload = one.payload else {
                found.append(CompositeField(
                    name: one.name, type: String.self, isOptional: true, kind: .bare, isCase: true))
                continue
            }
            guard let inside = fields(EnumCases.values(of: payload), depth: depth + 1) else { return nil }
            found.append(CompositeField(
                name: one.name, type: payload, isOptional: true, kind: .composite(inside), isCase: true))
        }
        return found
    }
}

private struct FieldDescription {
    var name: UnsafePointer<CChar>?
    var freeName: (@convention(c) (UnsafePointer<CChar>?) -> Void)?
    var isStrong = false
    var isVariable = false
}

@_silgen_name("swift_reflectionMirror_recursiveCount")
private func fieldCount(_ type: Any.Type) -> Int

@_silgen_name("swift_reflectionMirror_recursiveChildMetadata")
private func fieldType(
    _ type: Any.Type, index: Int, fieldMetadata: UnsafeMutablePointer<FieldDescription>
) -> Any.Type

/// The stored fields of a type, without an instance of it.
enum TypeFields {
    /// The runtime's numbers for a struct and an enum, at the start of a type's description.
    private static let structKind = 0x200
    private static let enumKind = 0x201
    private static let optionalKind = 0x202

    static func isOptional(_ type: Any.Type) -> Bool {
        kind(of: type) == optionalKind
    }

    static func isStruct(_ type: Any.Type) -> Bool {
        kind(of: type) == structKind
    }

    static func isEnum(_ type: Any.Type) -> Bool {
        kind(of: type) == enumKind
    }

    private static func kind(of type: Any.Type) -> Int {
        unsafeBitCast(type, to: UnsafeRawPointer.self).load(as: Int.self)
    }

    static func of(_ type: Any.Type) -> [(name: String, type: Any.Type)] {
        (0..<fieldCount(type)).map { index in
            var description = FieldDescription()
            let kind = fieldType(type, index: index, fieldMetadata: &description)
            let name = description.name.map { String(cString: $0) } ?? ""
            description.freeName?(description.name)
            return (name, kind)
        }
    }
}

/// Type names for schemas written to files, mangled as Apple writes them.
enum TypeNames {
    static func name(of type: Any.Type) -> String {
        _mangledTypeName(type) ?? String(reflecting: type)
    }

    static func type(named name: String) -> Any.Type {
        _typeByName(name) ?? Any.self
    }
}
