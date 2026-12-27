// The small list of named values a Bonjour service announces about itself.
//
// Used by games that advertise or find each other on the local network.
// Uses only Swift and Foundation: the record is the DNS text format, one length byte before each entry.
//
// Main parts, in order: one entry, the record and its bytes, reading it as a collection, listener use.

import Foundation
@_exported import Network

public struct NWTXTRecord: Sendable {
    public enum Entry: Hashable, CustomDebugStringConvertible, Sendable {
        case none
        case empty
        case string(String)
        case data(Data)

        public init(_ data: Data?) {
            guard let data = data else {
                self = .none
                return
            }
            if data.isEmpty {
                self = .empty
            } else if let text = String(data: data, encoding: .utf8) {
                self = .string(text)
            } else {
                self = .data(data)
            }
        }

        public var data: Data? {
            switch self {
            case .none: return nil
            case .empty: return Data()
            case .string(let text): return Data(text.utf8)
            case .data(let bytes): return bytes
            }
        }

        public var debugDescription: String {
            switch self {
            case .none: return "none"
            case .empty: return "empty"
            case .string(let text): return text
            case .data(let bytes): return "\(bytes.count) bytes"
            }
        }
    }

    // Kept in the order the keys arrived, as the record on the wire has an order.
    private var list: [(key: String, value: Entry)] = []

    public init(_ dictionary: [String: String] = [:]) {
        for key in dictionary.keys.sorted() { setEntry(.string(dictionary[key]!), for: key) }
    }

    public init(_ dataDictionary: [String: Data]) {
        for key in dataDictionary.keys.sorted() { setEntry(Entry(dataDictionary[key]), for: key) }
    }

    public init(_ entryDictionary: [String: Entry]) {
        for key in entryDictionary.keys.sorted() { setEntry(entryDictionary[key]!, for: key) }
    }

    public init(_ data: Data) {
        var rest = data[data.startIndex...]
        while let length = rest.first {
            rest = rest.dropFirst()
            let entry = rest.prefix(Int(length))
            rest = rest.dropFirst(Int(length))
            let parts = entry.split(separator: UInt8(ascii: "="), maxSplits: 1, omittingEmptySubsequences: false)
            guard let first = parts.first, !first.isEmpty, let key = String(data: Data(first), encoding: .utf8)
            else { continue }
            if index(of: key) == nil {
                list.append((key, parts.count > 1 ? Entry(Data(parts[1])) : .none))
            }
        }
    }

    // Keys differ only if they differ in more than letter case.
    private func index(of key: String) -> Int? {
        list.firstIndex { $0.key.caseInsensitiveCompare(key) == .orderedSame }
    }

    @discardableResult
    public mutating func setEntry(_ entry: Entry, for key: String) -> Bool {
        let length = key.utf8.count + (entry.data.map { $0.count + 1 } ?? 0)
        guard !key.isEmpty, !key.contains("="), length <= 255 else { return false }
        if let position = index(of: key) {
            list[position] = (key, entry)
        } else {
            list.append((key, entry))
        }
        return true
    }

    @discardableResult
    public mutating func removeEntry(key: String) -> Bool {
        guard let position = index(of: key) else { return false }
        list.remove(at: position)
        return true
    }

    public func getEntry(for key: String) -> Entry? {
        index(of: key).map { list[$0].value }
    }

    public var entries: [String: Entry] {
        Dictionary(uniqueKeysWithValues: list.map { ($0.key, $0.value) })
    }

    public var data: Data {
        var bytes = Data()
        for (key, value) in list {
            var entry = Data(key.utf8)
            if let held = value.data {
                entry.append(UInt8(ascii: "="))
                entry.append(held)
            }
            bytes.append(UInt8(truncatingIfNeeded: entry.count))
            bytes.append(entry)
        }
        return bytes
    }

    public subscript(key: String) -> String? {
        get {
            switch getEntry(for: key) {
            case .string(let text): return text
            case .empty: return ""
            default: return nil
            }
        }
        set {
            if let text = newValue {
                setEntry(.string(text), for: key)
            } else {
                removeEntry(key: key)
            }
        }
    }

    public var dictionary: [String: String] {
        var result: [String: String] = [:]
        for (key, _) in list {
            if let text = self[key] { result[key] = text }
        }
        return result
    }

    public var dataDictionary: [String: Data] {
        var result: [String: Data] = [:]
        for (key, value) in list {
            if let bytes = value.data { result[key] = bytes }
        }
        return result
    }
}

extension NWTXTRecord: Equatable {
    public static func == (lhs: NWTXTRecord, rhs: NWTXTRecord) -> Bool {
        lhs.entries == rhs.entries
    }
}

extension NWTXTRecord: Collection {
    public typealias Element = (key: String, value: Entry)

    public struct Index: Comparable {
        let position: Int

        public static func == (lhs: Index, rhs: Index) -> Bool { lhs.position == rhs.position }
        public static func < (lhs: Index, rhs: Index) -> Bool { lhs.position < rhs.position }
    }

    public var startIndex: Index { Index(position: 0) }
    public var endIndex: Index { Index(position: list.count) }
    public subscript(position: Index) -> Element { list[position.position] }
    public func index(after i: Index) -> Index { Index(position: i.position + 1) }
}

extension NWTXTRecord: CustomDebugStringConvertible {
    public var debugDescription: String {
        "[" + list.map { "\($0.key)=\($0.value.debugDescription)" }.joined(separator: ", ") + "]"
    }
}
