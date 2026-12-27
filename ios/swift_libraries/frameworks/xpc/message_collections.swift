// Wraps XPC arrays and dictionaries in Swift values.
//
// Used by games that build or read XPC messages.
// Uses the C XPC object and collection calls.
//
// Main parts, in order: descriptions, arrays, dictionaries, and dictionary literals.

@_exported import XPC
import Darwin

func describeObject(_ object: xpc_object_t) -> String {
    let bytes: UnsafeMutablePointer<CChar>? = xpc_copy_description(object)
    guard let bytes else { return "" }
    defer { free(bytes) }
    return String(cString: bytes)
}

public struct XPCArray: Hashable, CustomDebugStringConvertible {
    let object: xpc_object_t

    public init(_ value: xpc_object_t) {
        precondition(xpc_get_type(value) == XPC_TYPE_ARRAY)
        object = value
    }

    public init() { object = xpc_array_create(nil, 0) }

    public func withUnsafeUnderlyingArray<Result>(
        _ closure: (xpc_object_t) throws -> Result
    ) rethrows -> Result {
        try closure(object)
    }

    public var count: Int { xpc_array_get_count(object) }
    public var isEmpty: Bool { count == 0 }

    public subscript(index: Int) -> xpc_object_t? {
        get { (0..<count).contains(index) ? xpc_array_get_value(object, index) : nil }
        set {
            xpc_array_set_value(object, index, newValue ?? xpc_null_create())
        }
    }

    public subscript(index: Int, as type: any OS_xpc_object.Type = xpc_object_t.self) -> xpc_object_t? {
        let value: xpc_object_t? = self[index]
        return value
    }

    public subscript(index: Int, as type: xpc_type_t) -> xpc_object_t? {
        let value: xpc_object_t? = self[index]
        guard let value, xpc_get_type(value) == type else { return nil }
        return value
    }

    public static func == (left: Self, right: Self) -> Bool { xpc_equal(left.object, right.object) }

    public func hash(into hasher: inout Hasher) { hasher.combine(xpc_hash(object)) }

    public var debugDescription: String { describeObject(object) }

    public typealias IndexValuePair = (index: Int, value: xpc_object_t)

    public func forEach(_ body: (Int, xpc_object_t) throws -> Void) rethrows {
        for index in 0..<count {
            try body(index, xpc_array_get_value(object, index))
        }
    }

    public func forEach(_ body: (IndexValuePair) throws -> Void) rethrows {
        try forEach { (index: Int, value: xpc_object_t) in try body((index, value)) }
    }

    public func map<Result>(_ transform: (IndexValuePair) throws -> Result) rethrows -> [Result] {
        var results: [Result] = []
        results.reserveCapacity(count)
        try forEach { entry in results.append(try transform(entry)) }
        return results
    }

    public func copy(into destination: XPCArray) {
        forEach { (index: Int, value: xpc_object_t) in
            xpc_array_set_value(destination.object, index < destination.count ? index : -1, value)
        }
    }
}

public struct XPCDictionary: Hashable, CustomDebugStringConvertible {
    let object: xpc_object_t

    public init(_ value: xpc_object_t) {
        precondition(xpc_get_type(value) == XPC_TYPE_DICTIONARY)
        object = value
    }

    public init() { object = xpc_dictionary_create(nil, nil, 0) }

    public func withUnsafeUnderlyingDictionary<Result>(
        _ closure: (xpc_object_t) throws -> Result
    ) rethrows -> Result {
        try closure(object)
    }

    public var count: Int { xpc_dictionary_get_count(object) }
    public var isEmpty: Bool { count == 0 }

    public subscript(key: String) -> xpc_object_t? {
        get { key.withCString { xpc_dictionary_get_value(object, $0) } }
        set {
            key.withCString { xpc_dictionary_set_value(object, $0, newValue) }
        }
    }

    public subscript(key: String, as type: any OS_xpc_object.Type = xpc_object_t.self) -> xpc_object_t? {
        let value: xpc_object_t? = self[key]
        return value
    }

    public subscript(key: String, as type: xpc_type_t) -> xpc_object_t? {
        let value: xpc_object_t? = self[key]
        guard let value, xpc_get_type(value) == type else { return nil }
        return value
    }

    public static func == (left: Self, right: Self) -> Bool { xpc_equal(left.object, right.object) }

    public func hash(into hasher: inout Hasher) { hasher.combine(xpc_hash(object)) }

    public var debugDescription: String { describeObject(object) }

    public typealias KeyValuePair = (key: String, value: xpc_object_t)

    public func forEach(_ body: (String, xpc_object_t) throws -> Void) rethrows {
        var entries: [KeyValuePair] = []
        xpc_dictionary_apply(object) { name, value in
            entries.append((String(cString: name), value))
            return true
        }
        for (name, value) in entries { try body(name, value) }
    }

    public func forEach(_ body: (KeyValuePair) throws -> Void) rethrows {
        try forEach { (name: String, value: xpc_object_t) in try body((name, value)) }
    }

    public func map<Result>(_ transform: (KeyValuePair) throws -> Result) rethrows -> [Result] {
        var results: [Result] = []
        results.reserveCapacity(count)
        try forEach { entry in results.append(try transform(entry)) }
        return results
    }

    public func copy(into destination: XPCDictionary) {
        forEach { (name: String, value: xpc_object_t) in
            name.withCString { xpc_dictionary_set_value(destination.object, $0, value) }
        }
    }

    @discardableResult public func removeValue(forKey key: String) -> xpc_object_t? {
        let old: xpc_object_t? = self[key]
        key.withCString { xpc_dictionary_set_value(object, $0, nil) }
        return old
    }

    public var keys: [String] { map { $0.key } }
    public var values: [xpc_object_t] { map { $0.value } }

    public func reply(_ reply: XPCDictionary) {
        // Only a message that came over a connection can be answered.
        guard let answer = xpc_dictionary_create_reply(object),
            let connection = xpc_dictionary_get_remote_connection(answer)
        else { return }
        reply.copy(into: XPCDictionary(answer))
        xpc_connection_send_message(connection, answer)
    }

}

public struct XPCLiteralValue:
    ExpressibleByStringLiteral, ExpressibleByIntegerLiteral, ExpressibleByBooleanLiteral,
    ExpressibleByFloatLiteral
{
    let object: xpc_object_t

    public init(_ object: xpc_object_t) { self.object = object }

    public init(_ value: String) { self.init(value.withCString { xpc_string_create($0) }) }

    public init<Value: SignedInteger>(_ value: Value) { self.init(xpc_int64_create(Int64(value))) }

    public init<Value: UnsignedInteger>(_ value: Value) { self.init(xpc_uint64_create(UInt64(value))) }

    public init<Value: BinaryFloatingPoint>(_ value: Value) { self.init(xpc_double_create(Double(value))) }

    public init(_ value: Bool) { self.init(xpc_bool_create(value)) }

    public init(_ value: XPCDictionary) { self.init(value.object) }

    public init(stringLiteral value: String) { self.init(value) }
    public init(integerLiteral value: Int) { self.init(value) }
    public init(booleanLiteral value: Bool) { self.init(value) }
    public init(floatLiteral value: Double) { self.init(value) }
}

extension XPCDictionary: ExpressibleByDictionaryLiteral {
    public init(dictionaryLiteral elements: (String, XPCLiteralValue)...) {
        self.init()
        for (key, value) in elements {
            key.withCString { xpc_dictionary_set_value(object, $0, value.object) }
        }
    }
}
