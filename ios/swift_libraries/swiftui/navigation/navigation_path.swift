// Holds the values on a navigation stack and saves them for a later launch.
//
// Used by NavigationStack and by apps that save their place.
// Uses Swift's type names and Foundation's JSON coding.
//
// Main parts, in order: path values, NavigationPath, saved paths, and path bindings.

import Foundation

struct NavigationValue: Equatable {
    let value: AnyHashable
    let type: ObjectIdentifier
    let name: String

    init<Value: Hashable>(_ value: Value) {
        self.value = AnyHashable(value)
        let actual = Swift.type(of: self.value.base)
        type = ObjectIdentifier(actual)
        name = _mangledTypeName(actual) ?? String(reflecting: actual)
    }
}

public struct NavigationPath: Equatable {
    var values: [NavigationValue] = []

    public init() {}

    public init<Elements: Sequence>(_ elements: Elements) where Elements.Element: Hashable {
        values = elements.map(NavigationValue.init)
    }

    public init<Elements: Sequence>(_ elements: Elements) where Elements.Element: Hashable & Codable {
        values = elements.map(NavigationValue.init)
    }

    public init(_ codable: CodableRepresentation) {
        values = codable.entries.reversed().compactMap { entry in
            guard let kind = _typeByName(entry.type) as? any Decodable.Type,
                let data = entry.payload.data(using: .utf8),
                let decoded = try? JSONDecoder().decode(kind, from: data),
                let value = decoded as? any Hashable else { return nil }
            return NavigationValue(value)
        }
    }

    public var count: Int { return values.count }
    public var isEmpty: Bool { return values.isEmpty }

    public mutating func append<Value: Hashable>(_ value: Value) {
        values.append(NavigationValue(value))
    }

    public mutating func append<Value: Hashable & Codable>(_ value: Value) {
        values.append(NavigationValue(value))
    }

    public mutating func removeLast(_ count: Int = 1) { values.removeLast(count) }

    public var codable: CodableRepresentation? {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        var entries: [CodableRepresentation.Entry] = []
        for element in values.reversed() {
            guard let value = element.value.base as? any Codable,
                let data = try? encoder.encode(value),
                let payload = String(data: data, encoding: .utf8) else { return nil }
            entries.append(.init(type: element.name, payload: payload))
        }
        return CodableRepresentation(entries: entries)
    }

    public struct CodableRepresentation: Codable, Equatable {
        struct Entry: Equatable {
            let type: String
            let payload: String
        }

        let entries: [Entry]

        fileprivate init(entries: [Entry]) { self.entries = entries }

        public init(from decoder: any Decoder) throws {
            var pairs = try decoder.unkeyedContainer()
            var entries: [Entry] = []
            while !pairs.isAtEnd {
                let type = try pairs.decode(String.self)
                let payload = try pairs.decode(String.self)
                entries.append(.init(type: type, payload: payload))
            }
            self.entries = entries
        }

        public func encode(to encoder: any Encoder) throws {
            var pairs = encoder.unkeyedContainer()
            for entry in entries {
                try pairs.encode(entry.type)
                try pairs.encode(entry.payload)
            }
        }
    }
}

struct NavigationPathBinding {
    let read: () -> [NavigationValue]
    let write: ([NavigationValue]) -> Bool

    init(_ path: Binding<NavigationPath>) {
        read = { path.wrappedValue.values }
        write = { values in
            var changed = NavigationPath()
            changed.values = values
            path.wrappedValue = changed
            return true
        }
    }

    init<Path>(_ path: Binding<Path>)
    where Path: MutableCollection & RandomAccessCollection & RangeReplaceableCollection, Path.Element: Hashable {
        read = { path.wrappedValue.map(NavigationValue.init) }
        write = { values in
            let elements = values.compactMap { $0.value.base as? Path.Element }
            guard elements.count == values.count else { return false }
            path.wrappedValue = Path(elements)
            return true
        }
    }
}
