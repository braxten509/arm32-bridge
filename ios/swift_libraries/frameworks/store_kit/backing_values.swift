// The loose JSON values that the store's answers are made of.
//
// Used by products, transactions and renewal information, and by the code Swift copies into games.
// Uses Foundation's and Core Foundation's value types.
//
// Main parts, in order: the value, reaching into it, Foundation's forms, and coding.

import CoreFoundation
import Foundation

@usableFromInline
internal enum BackingValue: Equatable, Hashable {
    case string(String)
    case number(Double)
    case bigInt(Int64)
    case bool(Bool)
    case array([BackingValue])
    case dictionary([String: BackingValue])
    case `nil`

    public subscript(key: String) -> BackingValue {
        get {
            guard case .dictionary(let entries) = self else { return .nil }
            return entries[key] ?? .nil
        }
        set {
            var entries: [String: BackingValue] = [:]
            if case .dictionary(let existing) = self {
                entries = existing
            } else if case .nil = self {
                entries = [:]
            } else {
                return
            }
            if case .nil = newValue {
                entries[key] = Optional<BackingValue>.none
            } else {
                entries[key] = newValue
            }
            self = .dictionary(entries)
        }
    }

    public subscript(index: Int) -> BackingValue {
        get {
            guard case .array(let items) = self, items.indices.contains(index) else { return .nil }
            return items[index]
        }
        set {
            guard case .array(var items) = self, items.indices.contains(index) else { return }
            items[index] = newValue
            self = .array(items)
        }
    }

    /// The largest whole number that a `Double` keeps exactly.
    private static let exactLimit: Int64 = 1 << 53

    @usableFromInline
    internal init(foundation: Any) throws {
        switch foundation {
        case is NSNull:
            self = .nil
        case let text as String:
            self = .string(text)
        case let number as NSNumber:
            if CFGetTypeID(number) == CFBooleanGetTypeID() {
                self = .bool(number.boolValue)
            } else if CFNumberIsFloatType(number) || abs(number.doubleValue) <= Double(BackingValue.exactLimit) {
                self = .number(number.doubleValue)
            } else {
                self = .bigInt(number.int64Value)
            }
        case let items as [Any]:
            self = .array(try items.map { try BackingValue(foundation: $0) })
        case let entries as [String: Any]:
            self = .dictionary(try entries.mapValues { try BackingValue(foundation: $0) })
        default:
            throw EncodingError.invalidValue(
                foundation, EncodingError.Context(codingPath: [], debugDescription: "This value is not JSON.")
            )
        }
    }

    @usableFromInline
    internal init<Number: BinaryInteger>(_ value: Number) {
        if let small = Int64(exactly: value), small.magnitude <= UInt64(BackingValue.exactLimit) {
            self = .number(Double(small))
        } else {
            self = .bigInt(Int64(truncatingIfNeeded: value))
        }
    }

    @usableFromInline
    internal var foundation: Any {
        switch self {
        case .string(let text): return text
        case .number(let number): return number
        case .bigInt(let number): return number
        case .bool(let flag): return flag
        case .array(let items): return items.map { $0.foundation }
        case .dictionary(let entries): return entries.mapValues { $0.foundation }
        case .nil: return NSNull()
        }
    }

    @usableFromInline
    internal var xpcAllowed: NSObject? {
        switch self {
        case .string(let text): return text as NSString
        case .number(let number): return number as NSNumber
        case .bigInt(let number): return number as NSNumber
        case .bool(let flag): return flag as NSNumber
        case .array(let items): return items.compactMap { $0.xpcAllowed } as NSArray
        case .dictionary(let entries): return entries.compactMapValues { $0.xpcAllowed } as NSDictionary
        case .nil: return nil
        }
    }

    @usableFromInline
    internal var type: any Any.Type {
        switch self {
        case .string: return String.self
        case .number: return Double.self
        case .bigInt: return Int64.self
        case .bool: return Bool.self
        case .array: return [BackingValue].self
        case .dictionary: return [String: BackingValue].self
        case .nil: return Optional<BackingValue>.self
        }
    }

    @usableFromInline
    internal var isNil: Bool {
        if case .nil = self { return true }
        return false
    }

    @usableFromInline
    internal static func == (a: BackingValue, b: BackingValue) -> Bool {
        switch (a, b) {
        case (.string(let left), .string(let right)): return left == right
        case (.number(let left), .number(let right)): return left == right
        case (.bigInt(let left), .bigInt(let right)): return left == right
        case (.bool(let left), .bool(let right)): return left == right
        case (.array(let left), .array(let right)): return left == right
        case (.dictionary(let left), .dictionary(let right)): return left == right
        case (.nil, .nil): return true
        default: return false
        }
    }

    @usableFromInline
    internal func hash(into hasher: inout Hasher) {
        switch self {
        case .string(let text):
            hasher.combine(0)
            hasher.combine(text)
        case .number(let number):
            hasher.combine(1)
            hasher.combine(number)
        case .bigInt(let number):
            hasher.combine(2)
            hasher.combine(number)
        case .bool(let flag):
            hasher.combine(3)
            hasher.combine(flag)
        case .array(let items):
            hasher.combine(4)
            hasher.combine(items)
        case .dictionary(let entries):
            hasher.combine(5)
            hasher.combine(entries)
        case .nil:
            hasher.combine(6)
        }
    }

    @usableFromInline
    internal var hashValue: Int {
        @usableFromInline get {
            var hasher = Hasher()
            hash(into: &hasher)
            return hasher.finalize()
        }
    }

    /// The whole value as the bytes of a JSON text, keys in order.
    var jsonData: Data {
        guard !isNil, let data = try? JSONSerialization.data(
            withJSONObject: foundation, options: [.sortedKeys, .fragmentsAllowed]
        ) else {
            return Data()
        }
        return data
    }
}

extension BackingValue: CustomStringConvertible {
    public var description: String { String(decoding: jsonData, as: UTF8.self) }
}

extension BackingValue: CustomDebugStringConvertible {
    public var debugDescription: String {
        guard !isNil, let data = try? JSONSerialization.data(
            withJSONObject: foundation, options: [.sortedKeys, .prettyPrinted, .fragmentsAllowed]
        ) else {
            return "null"
        }
        return String(decoding: data, as: UTF8.self)
    }
}

extension BackingValue: Sendable {}

extension BackingValue {
    @usableFromInline
    internal func value<Value>(
        atKeyPath keyPath: String..., sentinel: @autoclosure () -> Value, transform: (BackingValue) -> Value?
    ) -> Value {
        var current = self
        for key in keyPath {
            current = current[key]
            if case .nil = current {
                return sentinel()
            }
        }
        return transform(current) ?? sentinel()
    }
}

extension BackingValue: Decodable {
    public init(from decoder: any Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .nil
        } else if let flag = try? container.decode(Bool.self) {
            self = .bool(flag)
        } else if let whole = try? container.decode(Int64.self) {
            self = BackingValue(whole)
        } else if let number = try? container.decode(Double.self) {
            self = .number(number)
        } else if let text = try? container.decode(String.self) {
            self = .string(text)
        } else if let items = try? container.decode([BackingValue].self) {
            self = .array(items)
        } else {
            self = .dictionary(try container.decode([String: BackingValue].self))
        }
    }
}

extension BackingValue: Encodable {
    @usableFromInline
    internal func encode(to encoder: any Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .string(let text): try container.encode(text)
        case .number(let number):
            if let whole = Int64(exactly: number) {
                try container.encode(whole)
            } else {
                try container.encode(number)
            }
        case .bigInt(let number): try container.encode(number)
        case .bool(let flag): try container.encode(flag)
        case .array(let items): try container.encode(items)
        case .dictionary(let entries): try container.encode(entries)
        case .nil: try container.encodeNil()
        }
    }
}
