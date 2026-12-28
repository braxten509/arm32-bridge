// A decoder over values already in memory, to build an app's structs back from their stored parts.
//
// Used by value_conversion.swift for composite values and by the snapshots of custom data stores.
// Uses value_conversion.swift for single values.
//
// Main parts, in order: the record, the decoder, its keyed, unkeyed and single containers.

import Foundation

/// Named parts in the order their struct declares them.
struct TreeRecord {
    var names: [String]
    var values: [String: Any]
}

struct TreeDecoder: Decoder {
    let value: Any?
    var codingPath: [any CodingKey] = []
    var userInfo: [CodingUserInfoKey: Any] { [:] }

    /// `stored` as a value of `type`: as it is, converted, taken out of a blob, or decoded part by part.
    static func value<Value: Decodable>(_ type: Value.Type, from stored: Any?) throws -> Value {
        if let stored = ValueConversion.flattened(stored) {
            if let kind = ValueKind.plain(Value.self),
               let converted = ValueConversion.swiftValue(stored, kind, Value.self) as? Value {
                return converted
            }
            if let same = stored as? Value, !(stored is NSNumber) { return same }
            if let data = stored as? Data { return try ValueConversion.decodeBlob(Value.self, from: data) }
        }
        return try Value(from: TreeDecoder(value: stored))
    }

    func container<Key: CodingKey>(keyedBy type: Key.Type) throws -> KeyedDecodingContainer<Key> {
        if let record = value as? TreeRecord {
            return KeyedDecodingContainer(TreeKeys<Key>(record: record, codingPath: codingPath))
        }
        if let map = value as? [String: Any] {
            let record = TreeRecord(names: map.keys.sorted(), values: map)
            return KeyedDecodingContainer(TreeKeys<Key>(record: record, codingPath: codingPath))
        }
        throw mismatch([String: Any].self)
    }

    func unkeyedContainer() throws -> any UnkeyedDecodingContainer {
        guard let list = value as? [Any] else { throw mismatch([Any].self) }
        return TreeList(list: list, codingPath: codingPath)
    }

    func singleValueContainer() throws -> any SingleValueDecodingContainer {
        TreeSingle(value: value, codingPath: codingPath)
    }

    private func mismatch(_ type: Any.Type) -> DecodingError {
        .typeMismatch(type, DecodingError.Context(codingPath: codingPath, debugDescription: "Another kind of value"))
    }
}

/// Keys of one record. A key renamed by the struct's `CodingKeys` is found by when it is first asked for,
/// as a struct's own decoding asks for its fields in their order.
private final class TreeKeys<Key: CodingKey>: KeyedDecodingContainerProtocol {
    let record: TreeRecord
    var codingPath: [any CodingKey]
    private var asked: [String] = []

    init(record: TreeRecord, codingPath: [any CodingKey]) {
        self.record = record
        self.codingPath = codingPath
    }

    var allKeys: [Key] { record.values.keys.compactMap { Key(stringValue: $0) } }

    private func found(_ key: Key) -> Any? {
        let name = key.stringValue
        if record.names.contains(name) || record.values[name] != nil { return record.values[name] }
        if !asked.contains(name) { asked.append(name) }
        let place = asked.firstIndex(of: name)!
        let unclaimed = record.names
        return place < unclaimed.count ? record.values[unclaimed[place]] : nil
    }

    func contains(_ key: Key) -> Bool { found(key) != nil }

    func decodeNil(forKey key: Key) throws -> Bool { found(key) == nil }

    private func read<Value: Decodable>(_ type: Value.Type, _ key: Key) throws -> Value {
        guard let value = found(key) else {
            throw DecodingError.keyNotFound(
                key, DecodingError.Context(codingPath: codingPath, debugDescription: "No value"))
        }
        return try TreeDecoder.value(type, from: value)
    }

    func decode(_ type: Bool.Type, forKey key: Key) throws -> Bool { try read(type, key) }
    func decode(_ type: String.Type, forKey key: Key) throws -> String { try read(type, key) }
    func decode(_ type: Double.Type, forKey key: Key) throws -> Double { try read(type, key) }
    func decode(_ type: Float.Type, forKey key: Key) throws -> Float { try read(type, key) }
    func decode(_ type: Int.Type, forKey key: Key) throws -> Int { try read(type, key) }
    func decode(_ type: Int8.Type, forKey key: Key) throws -> Int8 { try read(type, key) }
    func decode(_ type: Int16.Type, forKey key: Key) throws -> Int16 { try read(type, key) }
    func decode(_ type: Int32.Type, forKey key: Key) throws -> Int32 { try read(type, key) }
    func decode(_ type: Int64.Type, forKey key: Key) throws -> Int64 { try read(type, key) }
    func decode(_ type: UInt.Type, forKey key: Key) throws -> UInt { try read(type, key) }
    func decode(_ type: UInt8.Type, forKey key: Key) throws -> UInt8 { try read(type, key) }
    func decode(_ type: UInt16.Type, forKey key: Key) throws -> UInt16 { try read(type, key) }
    func decode(_ type: UInt32.Type, forKey key: Key) throws -> UInt32 { try read(type, key) }
    func decode(_ type: UInt64.Type, forKey key: Key) throws -> UInt64 { try read(type, key) }
    func decode<Value: Decodable>(_ type: Value.Type, forKey key: Key) throws -> Value { try read(type, key) }

    func nestedContainer<NestedKey: CodingKey>(
        keyedBy type: NestedKey.Type, forKey key: Key
    ) throws -> KeyedDecodingContainer<NestedKey> {
        try TreeDecoder(value: found(key), codingPath: codingPath + [key]).container(keyedBy: type)
    }

    func nestedUnkeyedContainer(forKey key: Key) throws -> any UnkeyedDecodingContainer {
        try TreeDecoder(value: found(key), codingPath: codingPath + [key]).unkeyedContainer()
    }

    func superDecoder() throws -> any Decoder { TreeDecoder(value: record, codingPath: codingPath) }

    func superDecoder(forKey key: Key) throws -> any Decoder {
        TreeDecoder(value: found(key), codingPath: codingPath + [key])
    }
}

private struct TreeList: UnkeyedDecodingContainer {
    let list: [Any]
    var codingPath: [any CodingKey]
    var currentIndex = 0

    var count: Int? { list.count }
    var isAtEnd: Bool { currentIndex >= list.count }

    private mutating func next() throws -> Any {
        guard !isAtEnd else {
            throw DecodingError.valueNotFound(
                Any.self, DecodingError.Context(codingPath: codingPath, debugDescription: "No more values"))
        }
        defer { currentIndex += 1 }
        return list[currentIndex]
    }

    private mutating func read<Value: Decodable>(_ type: Value.Type) throws -> Value {
        try TreeDecoder.value(type, from: next())
    }

    mutating func decodeNil() throws -> Bool {
        if !isAtEnd, list[currentIndex] is NSNull {
            currentIndex += 1
            return true
        }
        return false
    }

    mutating func decode(_ type: Bool.Type) throws -> Bool { try read(type) }
    mutating func decode(_ type: String.Type) throws -> String { try read(type) }
    mutating func decode(_ type: Double.Type) throws -> Double { try read(type) }
    mutating func decode(_ type: Float.Type) throws -> Float { try read(type) }
    mutating func decode(_ type: Int.Type) throws -> Int { try read(type) }
    mutating func decode(_ type: Int8.Type) throws -> Int8 { try read(type) }
    mutating func decode(_ type: Int16.Type) throws -> Int16 { try read(type) }
    mutating func decode(_ type: Int32.Type) throws -> Int32 { try read(type) }
    mutating func decode(_ type: Int64.Type) throws -> Int64 { try read(type) }
    mutating func decode(_ type: UInt.Type) throws -> UInt { try read(type) }
    mutating func decode(_ type: UInt8.Type) throws -> UInt8 { try read(type) }
    mutating func decode(_ type: UInt16.Type) throws -> UInt16 { try read(type) }
    mutating func decode(_ type: UInt32.Type) throws -> UInt32 { try read(type) }
    mutating func decode(_ type: UInt64.Type) throws -> UInt64 { try read(type) }
    mutating func decode<Value: Decodable>(_ type: Value.Type) throws -> Value { try read(type) }

    mutating func nestedContainer<NestedKey: CodingKey>(
        keyedBy type: NestedKey.Type
    ) throws -> KeyedDecodingContainer<NestedKey> {
        try TreeDecoder(value: next(), codingPath: codingPath).container(keyedBy: type)
    }

    mutating func nestedUnkeyedContainer() throws -> any UnkeyedDecodingContainer {
        try TreeDecoder(value: next(), codingPath: codingPath).unkeyedContainer()
    }

    mutating func superDecoder() throws -> any Decoder {
        TreeDecoder(value: try next(), codingPath: codingPath)
    }
}

private struct TreeSingle: SingleValueDecodingContainer {
    let value: Any?
    var codingPath: [any CodingKey]

    func decodeNil() -> Bool { value == nil || value is NSNull }

    private func read<Value: Decodable>(_ type: Value.Type) throws -> Value {
        guard let value else {
            throw DecodingError.valueNotFound(
                type, DecodingError.Context(codingPath: codingPath, debugDescription: "No value"))
        }
        if let kind = ValueKind.plain(Value.self),
           let converted = ValueConversion.swiftValue(value, kind, Value.self) as? Value {
            return converted
        }
        if let same = value as? Value { return same }
        return try Value(from: TreeDecoder(value: value, codingPath: codingPath))
    }

    func decode(_ type: Bool.Type) throws -> Bool { try read(type) }
    func decode(_ type: String.Type) throws -> String { try read(type) }
    func decode(_ type: Double.Type) throws -> Double { try read(type) }
    func decode(_ type: Float.Type) throws -> Float { try read(type) }
    func decode(_ type: Int.Type) throws -> Int { try read(type) }
    func decode(_ type: Int8.Type) throws -> Int8 { try read(type) }
    func decode(_ type: Int16.Type) throws -> Int16 { try read(type) }
    func decode(_ type: Int32.Type) throws -> Int32 { try read(type) }
    func decode(_ type: Int64.Type) throws -> Int64 { try read(type) }
    func decode(_ type: UInt.Type) throws -> UInt { try read(type) }
    func decode(_ type: UInt8.Type) throws -> UInt8 { try read(type) }
    func decode(_ type: UInt16.Type) throws -> UInt16 { try read(type) }
    func decode(_ type: UInt32.Type) throws -> UInt32 { try read(type) }
    func decode(_ type: UInt64.Type) throws -> UInt64 { try read(type) }
    func decode<Value: Decodable>(_ type: Value.Type) throws -> Value { try read(type) }
}
