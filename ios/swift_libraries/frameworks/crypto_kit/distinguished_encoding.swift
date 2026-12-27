// Reads and writes the byte and text forms that keys and signatures travel in.
//
// Used by the NIST curve keys and their signatures.
// Uses Foundation's base 64.
//
// Main parts, in order: writing fields, reading fields, and the text envelope.

import Foundation

enum Distinguished {
    static let integer: UInt8 = 0x02
    static let bitString: UInt8 = 0x03
    static let octetString: UInt8 = 0x04
    static let objectIdentifier: UInt8 = 0x06
    static let sequence: UInt8 = 0x30

    static func field(_ tag: UInt8, _ contents: [UInt8]) -> [UInt8] {
        var length: [UInt8] = []
        if contents.count < 128 {
            length = [UInt8(contents.count)]
        } else {
            var rest = contents.count
            while rest > 0 {
                length.insert(UInt8(truncatingIfNeeded: rest), at: 0)
                rest >>= 8
            }
            length.insert(0x80 | UInt8(length.count), at: 0)
        }
        return [tag] + length + contents
    }

    static func number(_ magnitude: [UInt8]) -> [UInt8] {
        var digits = Array(magnitude.drop { $0 == 0 })
        if digits.first.map({ $0 >= 0x80 }) ?? true {
            digits.insert(0, at: 0)
        }
        return field(integer, digits)
    }
}

struct DistinguishedReader {
    private var rest: ArraySlice<UInt8>

    init(_ bytes: ArraySlice<UInt8>) { rest = bytes }

    var nextTag: UInt8? { rest.first }

    mutating func next() throws -> (tag: UInt8, contents: ArraySlice<UInt8>) {
        guard let tag = rest.popFirst() else { throw CryptoKitASN1Error.truncatedASN1Field }
        guard tag & 0x1f != 0x1f else { throw CryptoKitASN1Error.invalidFieldIdentifier }
        guard let first = rest.popFirst() else { throw CryptoKitASN1Error.truncatedASN1Field }
        var length = Int(first)
        if first >= 0x80 {
            let count = Int(first & 0x7f)
            guard count > 0, count <= 4 else { throw CryptoKitASN1Error.unsupportedFieldLength }
            guard rest.count >= count else { throw CryptoKitASN1Error.truncatedASN1Field }
            guard rest.first != 0 else { throw CryptoKitASN1Error.unsupportedFieldLength }
            length = rest.prefix(count).reduce(0) { $0 << 8 | Int($1) }
            guard length >= 128 else { throw CryptoKitASN1Error.unsupportedFieldLength }
            rest = rest.dropFirst(count)
        }
        guard rest.count >= length else { throw CryptoKitASN1Error.truncatedASN1Field }
        let contents = rest.prefix(length)
        rest = rest.dropFirst(length)
        return (tag, contents)
    }

    mutating func read(_ tag: UInt8) throws -> ArraySlice<UInt8> {
        let field = try next()
        guard field.tag == tag else { throw CryptoKitASN1Error.unexpectedFieldType }
        return field.contents
    }

    /// A whole number that is not negative, without the zero that keeps its sign.
    mutating func number() throws -> [UInt8] {
        let digits = Array(try read(Distinguished.integer))
        guard let first = digits.first, first < 0x80 else { throw CryptoKitASN1Error.invalidASN1IntegerEncoding }
        if digits.count > 1 && first == 0 && digits[1] < 0x80 {
            throw CryptoKitASN1Error.invalidASN1IntegerEncoding
        }
        return Array(digits.drop { $0 == 0 })
    }

    func finish() throws {
        guard rest.isEmpty else { throw CryptoKitASN1Error.invalidASN1Object }
    }

    /// The contents of the one sequence that makes up all of `bytes`.
    static func onlySequence(_ bytes: [UInt8]) throws -> DistinguishedReader {
        var outer = DistinguishedReader(bytes[...])
        let contents = try outer.read(Distinguished.sequence)
        try outer.finish()
        return DistinguishedReader(contents)
    }
}

enum TextEnvelope {
    static func write(_ label: String, _ bytes: [UInt8]) -> String {
        let text = Array(Data(bytes).base64EncodedString().utf8)
        var lines = ["-----BEGIN \(label)-----"]
        for start in stride(from: 0, to: text.count, by: 64) {
            lines.append(String(decoding: text[start..<min(start + 64, text.count)], as: UTF8.self))
        }
        lines.append("-----END \(label)-----")
        return lines.joined(separator: "\n")
    }

    static func read(_ text: String) throws -> (label: String, bytes: [UInt8]) {
        let lines = text.split { $0.isNewline }.map { line in
            String(line.drop { $0.isWhitespace }.reversed().drop { $0.isWhitespace }.reversed())
        }.filter { !$0.isEmpty }
        guard lines.count >= 2, let first = lines.first, let last = lines.last,
              first.hasPrefix("-----BEGIN "), first.hasSuffix("-----") else {
            throw CryptoKitASN1Error.invalidPEMDocument
        }
        let label = String(first.dropFirst(11).dropLast(5))
        guard last == "-----END \(label)-----",
              let data = Data(base64Encoded: lines.dropFirst().dropLast().joined()) else {
            throw CryptoKitASN1Error.invalidPEMDocument
        }
        return (label, Array(data))
    }
}
