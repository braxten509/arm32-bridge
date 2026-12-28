// What a music item is made of: the JSON of Apple Music's published API, kept as it came.
//
// Used by every item type of this folder. Items only come from decoding, as no catalog is reached here.
// Uses Foundation's JSON coders to read one value as the type a property names.
//
// Main parts, in order: a JSON value, an item's values, and reading them.

import Foundation

indirect enum JSONValue: Codable, Hashable, Sendable {
    case null
    case truth(Bool)
    case whole(Int)
    case number(Double)
    case text(String)
    case list([JSONValue])
    case table([String: JSONValue])

    init(from decoder: any Decoder) throws {
        let single = try decoder.singleValueContainer()
        if single.decodeNil() {
            self = .null
        } else if let value = try? single.decode(Bool.self) {
            self = .truth(value)
        } else if let value = try? single.decode(Int.self) {
            self = .whole(value)
        } else if let value = try? single.decode(Double.self) {
            self = .number(value)
        } else if let value = try? single.decode(String.self) {
            self = .text(value)
        } else if let value = try? single.decode([JSONValue].self) {
            self = .list(value)
        } else {
            self = .table(try single.decode([String: JSONValue].self))
        }
    }

    func encode(to encoder: any Encoder) throws {
        var single = encoder.singleValueContainer()
        switch self {
        case .null: try single.encodeNil()
        case .truth(let value): try single.encode(value)
        case .whole(let value): try single.encode(value)
        case .number(let value): try single.encode(value)
        case .text(let value): try single.encode(value)
        case .list(let value): try single.encode(value)
        case .table(let value): try single.encode(value)
        }
    }

    /// This value read as `type`. Dates are written by the day or to the second.
    func read<Value: Decodable>(_ type: Value.Type) throws -> Value {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .custom { decoder in
            let written = try decoder.singleValueContainer().decode(String.self)
            let format = ISO8601DateFormatter()
            if written.count == 10 { format.formatOptions = [.withFullDate] }
            if let date = format.date(from: written) { return date }
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "Not a date: " + written))
        }
        let data = try JSONEncoder().encode([self])
        let read = try decoder.decode([Value].self, from: data)
        return read[0]
    }
}

struct ItemValues: Codable, Hashable, Sendable {
    let id: String
    let type: String
    let href: String?
    let attributes: [String: JSONValue]?
    let relationships: [String: JSONValue]?

    func decoded<Value: Decodable>(_ name: String) throws -> Value? {
        guard let value = attributes?[name], value != .null else { return nil }
        return try value.read(Value.self)
    }

    /// The items of a relationship, which the API lists under `data`.
    func decodedRelated<Item: MusicItem & Decodable>(_ name: String) throws -> MusicItemCollection<Item>? {
        guard let value = relationships?[name], value != .null else { return nil }
        return try value.read(MusicItemCollection<Item>.self)
    }

    func attribute<Value: Decodable>(_ name: String) -> Value? {
        return (try? decoded(name)) ?? nil
    }

    func related<Item: MusicItem & Decodable>(_ name: String) -> MusicItemCollection<Item>? {
        return (try? decodedRelated(name)) ?? nil
    }

    /// The first item of a relationship that holds one.
    func single<Item: Decodable>(_ name: String) -> Item? {
        guard case .table(let table)? = relationships?[name], case .list(let items)? = table["data"],
            let first = items.first
        else { return nil }
        return try? first.read(Item.self)
    }

    /// The API gives lengths in thousandths of a second.
    var seconds: TimeInterval? {
        guard let milliseconds: Double = attribute("durationInMillis") else { return nil }
        return milliseconds / 1000
    }

    func description(_ part: String) -> String? {
        guard case .table(let table)? = attributes?["description"], case .text(let text)? = table[part] else {
            return nil
        }
        return text
    }
}
