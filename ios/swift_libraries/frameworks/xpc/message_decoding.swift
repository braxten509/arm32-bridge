// Turns XPC messages back into codable Swift values.
//
// Used by the session and received message calls.
// Uses the form that `message_coding.swift` writes.
//
// Main parts, in order: unwrapping a message, the decoder, single values, lists and dictionaries.

import Darwin

func decodeMessage<Value: Decodable>(_ message: XPCDictionary) throws -> Value {
    let saved = message.withUnsafeUnderlyingDictionary { xpc_dictionary_get_value($0, codedValueKey) }
    guard let saved else { throw XPCRichError(reason: "The message holds no coded value") }
    return try Value(from: MessageDecoder(value: saved, codingPath: []))
}

private struct MessageDecoder: Decoder {
    let value: xpc_object_t
    let codingPath: [any CodingKey]
    var userInfo: [CodingUserInfoKey: Any] { [:] }

    func has(_ type: xpc_type_t) -> Bool { xpc_get_type(value) == type }

    func mismatch(_ wanted: Any.Type) -> DecodingError {
        let context = DecodingError.Context(codingPath: codingPath, debugDescription: "The message holds another type.")
        return DecodingError.typeMismatch(wanted, context)
    }

    func container<Key: CodingKey>(keyedBy type: Key.Type) throws -> KeyedDecodingContainer<Key> {
        guard has(XPC_TYPE_DICTIONARY) else { throw mismatch([String: Any].self) }
        return KeyedDecodingContainer(NamedDecoding(names: value, codingPath: codingPath))
    }

    func unkeyedContainer() throws -> any UnkeyedDecodingContainer {
        guard has(XPC_TYPE_ARRAY) else { throw mismatch([Any].self) }
        return ListDecoding(list: value, codingPath: codingPath)
    }

    func singleValueContainer() -> any SingleValueDecodingContainer { SingleDecoding(decoder: self) }
}

private struct SingleDecoding: SingleValueDecodingContainer {
    let decoder: MessageDecoder
    var codingPath: [any CodingKey] { decoder.codingPath }

    private func whole<Number: FixedWidthInteger>(_ type: Number.Type) throws -> Number {
        let number: Number?
        if decoder.has(XPC_TYPE_INT64) {
            number = Number(exactly: xpc_int64_get_value(decoder.value))
        } else if decoder.has(XPC_TYPE_UINT64) {
            number = Number(exactly: xpc_uint64_get_value(decoder.value))
        } else {
            throw decoder.mismatch(type)
        }
        guard let number else {
            let context = DecodingError.Context(
                codingPath: codingPath, debugDescription: "The number does not fit in \(type).")
            throw DecodingError.dataCorrupted(context)
        }
        return number
    }

    func decodeNil() -> Bool { decoder.has(XPC_TYPE_NULL) }

    func decode(_ type: Bool.Type) throws -> Bool {
        guard decoder.has(XPC_TYPE_BOOL) else { throw decoder.mismatch(type) }
        return xpc_bool_get_value(decoder.value)
    }

    func decode(_ type: String.Type) throws -> String {
        let bytes: UnsafePointer<CChar>? =
            decoder.has(XPC_TYPE_STRING) ? xpc_string_get_string_ptr(decoder.value) : nil
        guard let bytes else { throw decoder.mismatch(type) }
        return String(cString: bytes)
    }

    func decode(_ type: Double.Type) throws -> Double {
        guard decoder.has(XPC_TYPE_DOUBLE) else { throw decoder.mismatch(type) }
        return xpc_double_get_value(decoder.value)
    }

    func decode(_ type: Float.Type) throws -> Float { Float(try decode(Double.self)) }
    func decode(_ type: Int.Type) throws -> Int { try whole(type) }
    func decode(_ type: Int8.Type) throws -> Int8 { try whole(type) }
    func decode(_ type: Int16.Type) throws -> Int16 { try whole(type) }
    func decode(_ type: Int32.Type) throws -> Int32 { try whole(type) }
    func decode(_ type: Int64.Type) throws -> Int64 { try whole(type) }
    func decode(_ type: UInt.Type) throws -> UInt { try whole(type) }
    func decode(_ type: UInt8.Type) throws -> UInt8 { try whole(type) }
    func decode(_ type: UInt16.Type) throws -> UInt16 { try whole(type) }
    func decode(_ type: UInt32.Type) throws -> UInt32 { try whole(type) }
    func decode(_ type: UInt64.Type) throws -> UInt64 { try whole(type) }
    func decode<Value: Decodable>(_ type: Value.Type) throws -> Value { try Value(from: decoder) }
}

private struct ListDecoding: UnkeyedDecodingContainer {
    let list: xpc_object_t
    let codingPath: [any CodingKey]
    var currentIndex = 0

    init(list: xpc_object_t, codingPath: [any CodingKey]) { (self.list, self.codingPath) = (list, codingPath) }

    var count: Int? { xpc_array_get_count(list) }
    var isAtEnd: Bool { currentIndex >= xpc_array_get_count(list) }

    private func current(_ wanted: Any.Type) throws -> MessageDecoder {
        let path = codingPath + [PlaceKey(intValue: currentIndex)]
        guard !isAtEnd else {
            let context = DecodingError.Context(codingPath: path, debugDescription: "The list has no more values.")
            throw DecodingError.valueNotFound(wanted, context)
        }
        return MessageDecoder(value: xpc_array_get_value(list, currentIndex), codingPath: path)
    }

    mutating func decodeNil() throws -> Bool {
        guard try current(Any?.self).has(XPC_TYPE_NULL) else { return false }
        currentIndex += 1
        return true
    }

    mutating func decode<Value: Decodable>(_ type: Value.Type) throws -> Value {
        let value = try Value(from: current(type))
        currentIndex += 1
        return value
    }

    mutating func nestedContainer<Key: CodingKey>(keyedBy type: Key.Type) throws -> KeyedDecodingContainer<Key> {
        let nested = try current([String: Any].self).container(keyedBy: type)
        currentIndex += 1
        return nested
    }

    mutating func nestedUnkeyedContainer() throws -> any UnkeyedDecodingContainer {
        let nested = try current([Any].self).unkeyedContainer()
        currentIndex += 1
        return nested
    }

    mutating func superDecoder() throws -> any Decoder {
        let decoder = try current((any Decoder).self)
        currentIndex += 1
        return decoder
    }
}

private struct NamedDecoding<Key: CodingKey>: KeyedDecodingContainerProtocol {
    let names: xpc_object_t
    let codingPath: [any CodingKey]

    var allKeys: [Key] {
        var keys: [Key] = []
        xpc_dictionary_apply(names) { name, _ in
            if let key = Key(stringValue: String(cString: name)) { keys.append(key) }
            return true
        }
        return keys
    }

    func contains(_ key: Key) -> Bool { xpc_dictionary_get_value(names, key.stringValue) != nil }

    private func below(_ key: any CodingKey) throws -> MessageDecoder {
        guard let value = xpc_dictionary_get_value(names, key.stringValue) else {
            let context = DecodingError.Context(
                codingPath: codingPath, debugDescription: "The message has no value for \(key.stringValue).")
            throw DecodingError.keyNotFound(key, context)
        }
        return MessageDecoder(value: value, codingPath: codingPath + [key])
    }

    func decodeNil(forKey key: Key) throws -> Bool { try below(key).has(XPC_TYPE_NULL) }
    func decode<Value: Decodable>(_ type: Value.Type, forKey key: Key) throws -> Value {
        try Value(from: below(key))
    }

    func nestedContainer<Nested: CodingKey>(
        keyedBy type: Nested.Type, forKey key: Key
    ) throws -> KeyedDecodingContainer<Nested> {
        try below(key).container(keyedBy: type)
    }
    func nestedUnkeyedContainer(forKey key: Key) throws -> any UnkeyedDecodingContainer {
        try below(key).unkeyedContainer()
    }
    func superDecoder() throws -> any Decoder { try below(PlaceKey.parent) }
    func superDecoder(forKey key: Key) throws -> any Decoder { try below(key) }
}
