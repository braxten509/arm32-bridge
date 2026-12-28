// Moves single values between Swift's types and the objects Core Data keeps.
//
// Used by the context, the backing data, the snapshots and the predicate translation.
// Uses value_kinds.swift, value_tree.swift, enum_cases.swift and runtime_values.swift.
//
// Main parts, in order: to Core Data, back to Swift, numbers, and coded values.

import Foundation
import CoreData

enum ValueConversion {
    /// The value inside any number of `Optional`s, or nil.
    static func flattened(_ value: Any?) -> Any? {
        guard let value else { return nil }
        guard TypeFields.isOptional(Swift.type(of: value)) else { return value }
        return flattened(RuntimeValues.children(of: value).first?.value)
    }

    /// A Swift value as Core Data takes it for an attribute of this kind.
    static func stored(_ value: Any?, _ kind: ValueKind) -> Any? {
        guard let value = flattened(value) else { return nil }
        switch kind {
        case .flag:
            return (value as? Bool).map { NSNumber(value: $0) } ?? value as? NSNumber
        case .whole:
            if let number = value as? any BinaryInteger { return NSNumber(value: whole(number)) }
            return value as? NSNumber
        case .real:
            if let number = value as? Float { return NSNumber(value: number) }
            if let number = value as? CGFloat { return NSNumber(value: Double(number)) }
            return (value as? Double).map { NSNumber(value: $0) } ?? value as? NSNumber
        case .decimal:
            if let decimal = value as? Decimal { return NSDecimalNumber(decimal: decimal) }
            // A default written as a literal comes as a whole or a floating number.
            if let number = value as? any BinaryInteger { return NSDecimalNumber(value: whole(number)) }
            return (value as? Double).map { NSDecimalNumber(string: String($0)) }
        case .text:
            return (value as? String).map { $0 as NSString }
        case .date:
            return (value as? Date).map { $0 as NSDate }
        case .bytes:
            return (value as? Data).map { $0 as NSData }
        case .uuid:
            return (value as? UUID).map { NSUUID(uuidString: $0.uuidString)! }
        case .address:
            return (value as? URL).map { $0 as NSURL }
        case .raw(let inner):
            if let represented = value as? any RawRepresentable { return stored(rawValue(represented), inner) }
            return stored(value, inner)
        case .coded:
            guard let codable = value as? any Encodable else { return nil }
            return (try? encodeBlob(codable)).map { $0 as NSData }
        case .transformed:
            return value as AnyObject
        case .bare:
            return (value as? String).map { $0 as NSString }
        case .composite, .toOne, .toMany:
            return nil
        }
    }

    /// What Core Data or a snapshot holds, as a value of the unwrapped Swift type `type`.
    static func swiftValue(_ stored: Any?, _ kind: ValueKind, _ type: Any.Type) -> Any? {
        guard let stored = flattened(stored), !(stored is NSNull) else { return nil }
        switch kind {
        case .flag:
            return (stored as? NSNumber)?.boolValue ?? (stored as? Bool)
        case .whole, .real:
            return number(stored, as: type)
        case .decimal:
            if let decimal = stored as? Decimal { return decimal }
            if let number = stored as? NSDecimalNumber { return number.decimalValue }
            if let number = stored as? NSNumber { return NSDecimalNumber(string: number.stringValue).decimalValue }
            return (stored as? String).flatMap { Decimal(string: $0) }
        case .text:
            return stored as? String
        case .date:
            if let date = stored as? Date { return date }
            if let text = stored as? String { return ISO8601DateFormatter().date(from: text) }
            return (stored as? NSNumber).map { Date(timeIntervalSinceReferenceDate: $0.doubleValue) }
        case .bytes:
            if let data = stored as? Data { return data }
            return (stored as? String).flatMap { Data(base64Encoded: $0) }
        case .uuid:
            if let identifier = stored as? UUID { return identifier }
            if let identifier = stored as? NSUUID { return UUID(uuidString: identifier.uuidString) }
            // A tombstone holds the sixteen bytes the store has.
            if let data = stored as? Data, data.count == MemoryLayout<uuid_t>.size {
                return data.withUnsafeBytes { UUID(uuid: $0.loadUnaligned(as: uuid_t.self)) }
            }
            return (stored as? String).flatMap { UUID(uuidString: $0) }
        case .address:
            if let address = stored as? URL { return address }
            return (stored as? String).flatMap { URL(string: $0) }
        case .raw(let inner):
            guard let represented = type as? any RawRepresentable.Type else { return nil }
            return representedValue(represented, stored, inner)
        case .coded, .composite:
            if ValueKind.isSame(Swift.type(of: stored), type) { return stored }
            guard let decodable = type as? any Decodable.Type else { return nil }
            return try? TreeDecoder.value(decodable, from: stored)
        case .transformed:
            // A snapshot read from a file holds a list as a tree, which the list's own decoding takes.
            if stored is [Any], let decodable = type as? any Decodable.Type,
               let decoded = try? TreeDecoder.value(decodable, from: stored) {
                return decoded
            }
            return stored
        case .bare:
            // What the decoding of a case without values asks for.
            return TreeRecord(names: [], values: [:])
        case .toOne, .toMany:
            return stored
        }
    }

    private static func whole<Number: BinaryInteger>(_ number: Number) -> Int64 {
        Int64(truncatingIfNeeded: number)
    }

    private static func rawValue<Represented: RawRepresentable>(_ value: Represented) -> Any {
        value.rawValue
    }

    private static func representedValue<Represented: RawRepresentable>(
        _ type: Represented.Type, _ stored: Any, _ inner: ValueKind
    ) -> Any? {
        if let same = stored as? Represented { return same }
        guard let raw = swiftValue(stored, inner, Represented.RawValue.self) as? Represented.RawValue
        else { return nil }
        return Represented(rawValue: raw)
    }

    private static func number(_ stored: Any, as type: Any.Type) -> Any? {
        let number: NSNumber
        if let found = stored as? NSNumber {
            number = found
        } else if let text = stored as? String, let value = Double(text) {
            number = NSNumber(value: value)
        } else {
            return nil
        }
        if ValueKind.isSame(type, Int.self) { return number.intValue }
        if ValueKind.isSame(type, Int8.self) { return number.int8Value }
        if ValueKind.isSame(type, Int16.self) { return number.int16Value }
        if ValueKind.isSame(type, Int32.self) { return number.int32Value }
        if ValueKind.isSame(type, Int64.self) { return number.int64Value }
        if ValueKind.isSame(type, UInt.self) { return UInt(truncatingIfNeeded: number.int64Value) }
        if ValueKind.isSame(type, UInt8.self) { return number.uint8Value }
        if ValueKind.isSame(type, UInt16.self) { return number.uint16Value }
        if ValueKind.isSame(type, UInt32.self) { return number.uint32Value }
        if ValueKind.isSame(type, UInt64.self) { return UInt64(truncatingIfNeeded: number.int64Value) }
        if ValueKind.isSame(type, Float.self) { return number.floatValue }
        if ValueKind.isSame(type, CGFloat.self) { return CGFloat(number.doubleValue) }
        return number.doubleValue
    }

    static func encodeBlob<Value: Encodable>(_ value: Value) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        return try encoder.encode(value)
    }

    static func decodeBlob<Value: Decodable>(_ type: Value.Type, from data: Data) throws -> Value {
        try JSONDecoder().decode(type, from: data)
    }

    /// The parts of a composite value by their way through its fields.
    static func parts(of value: Any?, at path: [String]) -> Any? {
        var current = flattened(value)
        var rest = path[...]
        while let name = rest.popFirst() {
            guard let holder = current else { return nil }
            if TypeFields.isEnum(Swift.type(of: holder)) {
                // A case's name, then the name of one of its values; a bare case is its own part.
                guard let payload = EnumCases.payload(of: holder, case: name) else { return nil }
                guard let inner = rest.popFirst() else { return payload }
                current = flattened(EnumCases.value(named: inner, in: payload))
            } else {
                current = flattened(RuntimeValues.children(of: holder).first { $0.label == name }?.value)
            }
        }
        return current
    }

    /// The parts read from a store, built up into the tree a decoder reads; nil when all of them are empty.
    static func tree(_ fields: [CompositeField], at path: [String], _ parts: [[String]: Any]) -> TreeRecord? {
        var record = TreeRecord(names: fields.map(\.name), values: [:])
        for field in fields {
            let way = path + [field.name]
            if case .composite(let inner) = field.kind {
                if let nested = tree(inner, at: way, parts) { record.values[field.name] = nested }
            } else if let part = parts[way] {
                if case .coded = field.kind {
                    record.values[field.name] = part
                } else {
                    record.values[field.name] = swiftValue(part, field.kind, field.type) ?? part
                }
            }
        }
        if record.values.isEmpty { return nil }
        // In a struct that is there, a part that has to be there is, even with nothing in it. An enum's
        // other cases stay away.
        for field in fields where !field.isOptional && record.values[field.name] == nil {
            if case .composite(let inner) = field.kind { record.values[field.name] = empty(of: inner) }
        }
        return record
    }

    /// What a composite value that has to be there is read from when nothing of it is stored: a struct with
    /// every field empty, or the first case of an enum that may hold only empty values.
    static func empty(of fields: [CompositeField]) -> TreeRecord? {
        if !fields.contains(where: \.isCase) { return TreeRecord(names: fields.map(\.name), values: [:]) }
        for field in fields {
            if case .composite(let inner) = field.kind, inner.allSatisfy(\.isOptional) {
                let none = TreeRecord(names: inner.map(\.name), values: [:])
                return TreeRecord(names: fields.map(\.name), values: [field.name: none])
            }
        }
        return nil
    }
}
