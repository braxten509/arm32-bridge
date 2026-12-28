// JSON text read into generated content and written back, also while it is still arriving.
//
// Used by generated content, generation schemas and tool arguments.
// Uses nothing but the standard library.
//
// Main parts, in order: the reader, which keeps what it has when the text stops early, then the writer.

struct PartialJSON {
    struct Failure: Error {
        let position: Int
        let reason: String
    }

    private let bytes: [UInt8]
    private var index = 0
    private var firstValue = 0
    /// Set when the text ended inside a value: what was read so far is kept.
    private(set) var stoppedEarly = false

    init(_ text: String) {
        bytes = Array(text.utf8)
    }

    /// The whole text as one value. A text that only stops too soon gives what it had.
    static func read(_ text: String) throws -> (GeneratedContent, Bool) {
        var reader = PartialJSON(text)
        reader.skipSpaces()
        reader.firstValue = reader.index
        guard let value = try reader.value(depth: 0) else {
            throw Failure(position: 0, reason: "There is no JSON value in the text.")
        }
        reader.skipSpaces()
        if reader.index < reader.bytes.count {
            throw Failure(position: reader.index, reason: "Unexpected text after the JSON value.")
        }
        return (value, !reader.stoppedEarly)
    }

    private var current: UInt8? {
        index < bytes.count ? bytes[index] : nil
    }

    private mutating func skipSpaces() {
        while let byte = current, byte == 32 || byte == 10 || byte == 13 || byte == 9 {
            index += 1
        }
    }

    /// The next value, or nil when the text ends before one begins.
    private mutating func value(depth: Int) throws -> GeneratedContent? {
        if depth > 500 {
            throw Failure(position: index, reason: "The JSON is nested too deeply.")
        }
        skipSpaces()
        guard let byte = current else {
            stoppedEarly = true
            return nil
        }
        switch byte {
        case UInt8(ascii: "{"):
            return try object(depth: depth)
        case UInt8(ascii: "["):
            return try array(depth: depth)
        case UInt8(ascii: "\""):
            return GeneratedContent(kind: .string(try string()))
        case UInt8(ascii: "t"):
            return try word("true", .bool(true))
        case UInt8(ascii: "f"):
            return try word("false", .bool(false))
        case UInt8(ascii: "n"):
            return try word("null", .null)
        default:
            return try number()
        }
    }

    private mutating func word(_ spelled: String, _ kind: GeneratedContent.Kind) throws -> GeneratedContent? {
        for expected in spelled.utf8 {
            guard let byte = current else {
                stoppedEarly = true
                return nil
            }
            if byte != expected {
                throw Failure(position: index, reason: "Unexpected character in the JSON.")
            }
            index += 1
        }
        return GeneratedContent(kind: kind)
    }

    private mutating func number() throws -> GeneratedContent? {
        let start = index
        while let byte = current, "+-.eE0123456789".utf8.contains(byte) {
            index += 1
        }
        if start == index {
            throw Failure(position: index, reason: "Unexpected character in the JSON.")
        }
        var text = String(decoding: bytes[start..<index], as: UTF8.self)
        if current == nil {
            while let last = text.last, "+-.eE".contains(last) {
                text.removeLast()
                stoppedEarly = true
            }
        }
        if let number = Double(text) {
            // A number at the very end of a lone value could still get more digits.
            if current == nil && start == firstValue {
                stoppedEarly = true
            }
            if let whole = Int(text), whole.magnitude >= 1 << 53 {
                return GeneratedContent(integer: whole)
            }
            return GeneratedContent(kind: .number(number))
        }
        if current == nil {
            stoppedEarly = true
            return nil
        }
        throw Failure(position: start, reason: "The number is not valid.")
    }

    private mutating func string() throws -> String {
        index += 1
        var result: [UInt8] = []
        while let byte = current {
            index += 1
            if byte == UInt8(ascii: "\"") {
                return String(decoding: result, as: UTF8.self)
            }
            if byte != UInt8(ascii: "\\") {
                result.append(byte)
                continue
            }
            guard let escaped = current else { break }
            index += 1
            switch escaped {
            case UInt8(ascii: "n"): result.append(10)
            case UInt8(ascii: "t"): result.append(9)
            case UInt8(ascii: "r"): result.append(13)
            case UInt8(ascii: "b"): result.append(8)
            case UInt8(ascii: "f"): result.append(12)
            case UInt8(ascii: "u"):
                if let scalar = escapedScalar() {
                    result.append(contentsOf: Array(String(Character(scalar)).utf8))
                }
            default: result.append(escaped)
            }
        }
        stoppedEarly = true
        return String(decoding: result, as: UTF8.self)
    }

    private mutating func fourDigits() -> UInt32? {
        guard index + 4 <= bytes.count else {
            index = bytes.count
            return nil
        }
        let text = String(decoding: bytes[index..<index + 4], as: UTF8.self)
        index += 4
        return UInt32(text, radix: 16)
    }

    private mutating func escapedScalar() -> Unicode.Scalar? {
        guard let first = fourDigits() else { return nil }
        if first < 0xD800 || first > 0xDFFF {
            return Unicode.Scalar(first)
        }
        guard index + 2 <= bytes.count, bytes[index] == UInt8(ascii: "\\"), bytes[index + 1] == UInt8(ascii: "u")
        else { return nil }
        index += 2
        guard let second = fourDigits(), second >= 0xDC00, second <= 0xDFFF else { return nil }
        return Unicode.Scalar(0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00))
    }

    private mutating func array(depth: Int) throws -> GeneratedContent {
        index += 1
        var elements: [GeneratedContent] = []
        skipSpaces()
        if current == UInt8(ascii: "]") {
            index += 1
            return GeneratedContent(kind: .array(elements))
        }
        while true {
            guard let element = try value(depth: depth + 1) else { break }
            elements.append(element)
            skipSpaces()
            guard let byte = current else {
                stoppedEarly = true
                break
            }
            index += 1
            if byte == UInt8(ascii: "]") { break }
            if byte != UInt8(ascii: ",") {
                throw Failure(position: index - 1, reason: "Expected a comma or a closing bracket.")
            }
            skipSpaces()
            if current == UInt8(ascii: "]") {
                index += 1
                break
            }
        }
        return GeneratedContent(kind: .array(elements))
    }

    private mutating func object(depth: Int) throws -> GeneratedContent {
        index += 1
        var properties: [String: GeneratedContent] = [:]
        var keys: [String] = []
        func made() -> GeneratedContent {
            GeneratedContent(kind: .structure(properties: properties, orderedKeys: keys))
        }
        while true {
            skipSpaces()
            if current == UInt8(ascii: "}") {
                index += 1
                break
            }
            guard let opening = current else {
                stoppedEarly = true
                break
            }
            if opening != UInt8(ascii: "\"") {
                throw Failure(position: index, reason: "Expected a name in quotes.")
            }
            let key = try string()
            skipSpaces()
            guard let colon = current else {
                stoppedEarly = true
                break
            }
            if colon != UInt8(ascii: ":") {
                throw Failure(position: index, reason: "Expected a colon.")
            }
            index += 1
            guard let element = try value(depth: depth + 1) else { break }
            if properties[key] == nil {
                keys.append(key)
                properties[key] = element
            }
            skipSpaces()
            guard let byte = current else {
                stoppedEarly = true
                break
            }
            index += 1
            if byte == UInt8(ascii: "}") { break }
            if byte != UInt8(ascii: ",") {
                throw Failure(position: index - 1, reason: "Expected a comma or a closing brace.")
            }
        }
        return made()
    }
}

/// A number as JSON writes it: whole values without a fraction.
func jsonNumber(_ value: Double) -> String {
    if !value.isFinite {
        return "null"
    }
    if value == value.rounded(), abs(value) < 9.0e15 {
        return value == 0 && value.sign == .minus ? "-0" : String(Int64(value))
    }
    return "\(value)"
}

func jsonQuoted(_ text: String) -> String {
    var result = "\""
    for scalar in text.unicodeScalars {
        switch scalar {
        case "\"": result += "\\\""
        case "\\": result += "\\\\"
        case "\n": result += "\\n"
        case "\r": result += "\\r"
        case "\t": result += "\\t"
        default:
            if scalar.value < 32 {
                let hex = String(scalar.value, radix: 16)
                result += "\\u" + String(repeating: "0", count: 4 - hex.count) + hex
            } else {
                result.unicodeScalars.append(scalar)
            }
        }
    }
    return result + "\""
}
