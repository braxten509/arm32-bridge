// Reads the entries of a service's text record into a value of the game's own type.
//
// Used by games that announce settings with their service.
// Uses NWTXTRecord.
//
// Main parts, in order: the decoder, the reading of one text into a value, the three containers.

import Foundation
@_exported import Network

public struct TXTRecordDecoder: Sendable {
    public init() {}

    public func decode<T>(_ type: T.Type, from txtRecord: NWTXTRecord) throws -> T where T: Decodable {
        try T(from: RecordDecoder(entries: txtRecord.dictionary, codingPath: []))
    }
}

private func mismatch(_ type: Any.Type, _ path: [any CodingKey]) -> DecodingError {
    .typeMismatch(type, .init(codingPath: path, debugDescription: "The text record does not hold a \(type)."))
}

private func read<T: LosslessStringConvertible>(
    _ type: T.Type, _ text: String?, _ path: [any CodingKey]
) throws -> T {
    guard let text = text, let value = T(text) else { throw mismatch(type, path) }
    return value
}

private struct RecordDecoder: Decoder {
    let entries: [String: String]
    var codingPath: [any CodingKey]
    var userInfo: [CodingUserInfoKey: Any] { [:] }

    func container<Key: CodingKey>(keyedBy type: Key.Type) throws -> KeyedDecodingContainer<Key> {
        KeyedDecodingContainer(RecordEntries<Key>(entries: entries, codingPath: codingPath))
    }

    func unkeyedContainer() throws -> any UnkeyedDecodingContainer {
        throw mismatch([String].self, codingPath)
    }

    func singleValueContainer() throws -> any SingleValueDecodingContainer {
        throw mismatch(String.self, codingPath)
    }
}

/// One entry's text, read as a single value.
private struct EntryDecoder: Decoder, SingleValueDecodingContainer {
    let text: String
    var codingPath: [any CodingKey]
    var userInfo: [CodingUserInfoKey: Any] { [:] }

    func container<Key: CodingKey>(keyedBy type: Key.Type) throws -> KeyedDecodingContainer<Key> {
        throw mismatch([String: String].self, codingPath)
    }

    func unkeyedContainer() throws -> any UnkeyedDecodingContainer {
        throw mismatch([String].self, codingPath)
    }

    func singleValueContainer() throws -> any SingleValueDecodingContainer { self }

    func decodeNil() -> Bool { false }
    func decode(_ type: Bool.Type) throws -> Bool { try read(type, text, codingPath) }
    func decode(_ type: String.Type) throws -> String { text }
    func decode(_ type: Double.Type) throws -> Double { try read(type, text, codingPath) }
    func decode(_ type: Float.Type) throws -> Float { try read(type, text, codingPath) }
    func decode(_ type: Int.Type) throws -> Int { try read(type, text, codingPath) }
    func decode(_ type: Int8.Type) throws -> Int8 { try read(type, text, codingPath) }
    func decode(_ type: Int16.Type) throws -> Int16 { try read(type, text, codingPath) }
    func decode(_ type: Int32.Type) throws -> Int32 { try read(type, text, codingPath) }
    func decode(_ type: Int64.Type) throws -> Int64 { try read(type, text, codingPath) }
    func decode(_ type: UInt.Type) throws -> UInt { try read(type, text, codingPath) }
    func decode(_ type: UInt8.Type) throws -> UInt8 { try read(type, text, codingPath) }
    func decode(_ type: UInt16.Type) throws -> UInt16 { try read(type, text, codingPath) }
    func decode(_ type: UInt32.Type) throws -> UInt32 { try read(type, text, codingPath) }
    func decode(_ type: UInt64.Type) throws -> UInt64 { try read(type, text, codingPath) }

    func decode<T: Decodable>(_ type: T.Type) throws -> T {
        try T(from: self)
    }
}

private struct RecordEntries<Key: CodingKey>: KeyedDecodingContainerProtocol {
    let entries: [String: String]
    var codingPath: [any CodingKey]

    var allKeys: [Key] { entries.keys.compactMap { Key(stringValue: $0) } }

    func contains(_ key: Key) -> Bool { entries[key.stringValue] != nil }

    private func entry(_ key: Key) throws -> EntryDecoder {
        guard let text = entries[key.stringValue] else {
            throw DecodingError.keyNotFound(
                key, .init(codingPath: codingPath, debugDescription: "No such entry.")
            )
        }
        return EntryDecoder(text: text, codingPath: codingPath + [key])
    }

    func decodeNil(forKey key: Key) throws -> Bool { !contains(key) }
    func decode(_ type: Bool.Type, forKey key: Key) throws -> Bool { try entry(key).decode(type) }
    func decode(_ type: String.Type, forKey key: Key) throws -> String { try entry(key).decode(type) }
    func decode(_ type: Double.Type, forKey key: Key) throws -> Double { try entry(key).decode(type) }
    func decode(_ type: Float.Type, forKey key: Key) throws -> Float { try entry(key).decode(type) }
    func decode(_ type: Int.Type, forKey key: Key) throws -> Int { try entry(key).decode(type) }
    func decode(_ type: Int8.Type, forKey key: Key) throws -> Int8 { try entry(key).decode(type) }
    func decode(_ type: Int16.Type, forKey key: Key) throws -> Int16 { try entry(key).decode(type) }
    func decode(_ type: Int32.Type, forKey key: Key) throws -> Int32 { try entry(key).decode(type) }
    func decode(_ type: Int64.Type, forKey key: Key) throws -> Int64 { try entry(key).decode(type) }
    func decode(_ type: UInt.Type, forKey key: Key) throws -> UInt { try entry(key).decode(type) }
    func decode(_ type: UInt8.Type, forKey key: Key) throws -> UInt8 { try entry(key).decode(type) }
    func decode(_ type: UInt16.Type, forKey key: Key) throws -> UInt16 { try entry(key).decode(type) }
    func decode(_ type: UInt32.Type, forKey key: Key) throws -> UInt32 { try entry(key).decode(type) }
    func decode(_ type: UInt64.Type, forKey key: Key) throws -> UInt64 { try entry(key).decode(type) }

    func decode<T: Decodable>(_ type: T.Type, forKey key: Key) throws -> T {
        try T(from: entry(key))
    }

    func nestedContainer<NestedKey: CodingKey>(
        keyedBy type: NestedKey.Type, forKey key: Key
    ) throws -> KeyedDecodingContainer<NestedKey> {
        throw mismatch([String: String].self, codingPath + [key])
    }

    func nestedUnkeyedContainer(forKey key: Key) throws -> any UnkeyedDecodingContainer {
        throw mismatch([String].self, codingPath + [key])
    }

    func superDecoder() throws -> any Decoder {
        RecordDecoder(entries: entries, codingPath: codingPath)
    }

    func superDecoder(forKey key: Key) throws -> any Decoder { try entry(key) }
}
