// Turns codable Swift values into XPC messages.
//
// Used by the session and received message calls.
// Uses XPC's own numbers, texts, lists and dictionaries, so no other library is needed.
//
// Main parts, in order: wrapping a message, `CodedNode` (a value being built), the encoder, and its containers.

import Darwin

/// Both ends of a message are this library, so it may choose its own form.
let codedValueKey = "gamebridge.message"

func encodeMessage<Value: Encodable>(_ value: Value) throws -> XPCDictionary {
    let node = CodedNode()
    try node.fill(with: value, path: [])
    let message = XPCDictionary()
    message.withUnsafeUnderlyingDictionary { xpc_dictionary_set_value($0, codedValueKey, node.finished()) }
    return message
}

/// A key for places in lists, and for what a class encodes of its parent.
struct PlaceKey: CodingKey {
    let stringValue: String
    let intValue: Int?

    init(stringValue: String) { (self.stringValue, intValue) = (stringValue, nil) }
    init(intValue: Int) { (stringValue, self.intValue) = ("\(intValue)", intValue) }

    static let parent = PlaceKey(stringValue: "super")
}

/// A value that is still being built; containers may be asked for in any order.
private final class CodedNode {
    enum Content {
        case nothing
        case value(xpc_object_t)
        case list([CodedNode])
        case named([String: CodedNode])
    }

    var content = Content.nothing

    func finished() -> xpc_object_t {
        switch content {
        case .nothing: return xpc_null_create()
        case .value(let value): return value
        case .list(let nodes):
            let list = xpc_array_create(nil, 0)
            for node in nodes { xpc_array_append_value(list, node.finished()) }
            return list
        case .named(let nodes):
            let names = xpc_dictionary_create(nil, nil, 0)
            for (name, node) in nodes { xpc_dictionary_set_value(names, name, node.finished()) }
            return names
        }
    }

    func fill<Value: Encodable>(with value: Value, path: [any CodingKey]) throws {
        try value.encode(to: MessageEncoder(node: self, codingPath: path))
        // A value that encodes nothing is an empty dictionary, not a missing one.
        if case .nothing = content { content = .named([:]) }
    }

    func add() -> (node: CodedNode, place: Int) {
        var nodes: [CodedNode] = []
        if case .list(let known) = content { nodes = known }
        let node = CodedNode()
        nodes.append(node)
        content = .list(nodes)
        return (node, nodes.count - 1)
    }

    func child(_ name: String) -> CodedNode {
        var nodes: [String: CodedNode] = [:]
        if case .named(let known) = content { nodes = known }
        let node = CodedNode()
        nodes[name] = node
        content = .named(nodes)
        return node
    }

    var count: Int {
        if case .list(let nodes) = content { return nodes.count }
        return 0
    }
}

private struct MessageEncoder: Encoder {
    let node: CodedNode
    let codingPath: [any CodingKey]
    var userInfo: [CodingUserInfoKey: Any] { [:] }

    func container<Key: CodingKey>(keyedBy type: Key.Type) -> KeyedEncodingContainer<Key> {
        if case .named = node.content {} else { node.content = .named([:]) }
        return KeyedEncodingContainer(NamedEncoding(node: node, codingPath: codingPath))
    }

    func unkeyedContainer() -> any UnkeyedEncodingContainer {
        if case .list = node.content {} else { node.content = .list([]) }
        return ListEncoding(node: node, codingPath: codingPath)
    }

    func singleValueContainer() -> any SingleValueEncodingContainer {
        SingleEncoding(node: node, codingPath: codingPath)
    }
}

private struct SingleEncoding: SingleValueEncodingContainer {
    let node: CodedNode
    let codingPath: [any CodingKey]

    func encodeNil() { node.content = .value(xpc_null_create()) }
    func encode(_ value: Bool) { node.content = .value(xpc_bool_create(value)) }
    func encode(_ value: String) { node.content = .value(value.withCString { xpc_string_create($0) }) }
    func encode(_ value: Double) { node.content = .value(xpc_double_create(value)) }
    func encode(_ value: Float) { encode(Double(value)) }
    func encode(_ value: Int) { encode(Int64(value)) }
    func encode(_ value: Int8) { encode(Int64(value)) }
    func encode(_ value: Int16) { encode(Int64(value)) }
    func encode(_ value: Int32) { encode(Int64(value)) }
    func encode(_ value: Int64) { node.content = .value(xpc_int64_create(value)) }
    func encode(_ value: UInt) { encode(UInt64(value)) }
    func encode(_ value: UInt8) { encode(UInt64(value)) }
    func encode(_ value: UInt16) { encode(UInt64(value)) }
    func encode(_ value: UInt32) { encode(UInt64(value)) }
    func encode(_ value: UInt64) { node.content = .value(xpc_uint64_create(value)) }
    func encode<Value: Encodable>(_ value: Value) throws { try node.fill(with: value, path: codingPath) }
}

private struct ListEncoding: UnkeyedEncodingContainer {
    let node: CodedNode
    let codingPath: [any CodingKey]
    var count: Int { node.count }

    func encodeNil() { node.add().node.content = .value(xpc_null_create()) }

    func encode<Value: Encodable>(_ value: Value) throws {
        let (made, place) = node.add()
        try made.fill(with: value, path: codingPath + [PlaceKey(intValue: place)])
    }

    private func next() -> MessageEncoder {
        let (made, place) = node.add()
        return MessageEncoder(node: made, codingPath: codingPath + [PlaceKey(intValue: place)])
    }

    func nestedContainer<Key: CodingKey>(keyedBy type: Key.Type) -> KeyedEncodingContainer<Key> {
        next().container(keyedBy: type)
    }
    func nestedUnkeyedContainer() -> any UnkeyedEncodingContainer { next().unkeyedContainer() }
    func superEncoder() -> any Encoder { next() }
}

private struct NamedEncoding<Key: CodingKey>: KeyedEncodingContainerProtocol {
    let node: CodedNode
    let codingPath: [any CodingKey]

    func encodeNil(forKey key: Key) { node.child(key.stringValue).content = .value(xpc_null_create()) }

    func encode<Value: Encodable>(_ value: Value, forKey key: Key) throws {
        try node.child(key.stringValue).fill(with: value, path: codingPath + [key])
    }

    private func below(_ key: any CodingKey) -> MessageEncoder {
        MessageEncoder(node: node.child(key.stringValue), codingPath: codingPath + [key])
    }

    func nestedContainer<Nested: CodingKey>(
        keyedBy type: Nested.Type, forKey key: Key
    ) -> KeyedEncodingContainer<Nested> {
        below(key).container(keyedBy: type)
    }
    func nestedUnkeyedContainer(forKey key: Key) -> any UnkeyedEncodingContainer { below(key).unkeyedContainer() }
    func superEncoder() -> any Encoder { below(PlaceKey.parent) }
    func superEncoder(forKey key: Key) -> any Encoder { below(key) }
}
