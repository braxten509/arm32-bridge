// How the credential exchange format writes bytes, times and one-time password secrets.
//
// Used by the exchange documents and credentials of this folder.
// Uses Foundation's coding containers.
//
// Main parts, in order: web-safe base 64, base 32, then the coding container helpers.

import Foundation

extension Data {
    var webSafeText: String {
        base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    init?(webSafeText: String) {
        var text = webSafeText
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        while text.count % 4 != 0 {
            text.append("=")
        }
        self.init(base64Encoded: text)
    }

    private static var base32Letters: [Character] {
        Array("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567")
    }

    var base32Text: String {
        let letters = Data.base32Letters
        var text = ""
        var held = 0
        var heldBits = 0
        for byte in self {
            held = (held << 8 | Int(byte)) & 0xfff
            heldBits += 8
            while heldBits >= 5 {
                heldBits -= 5
                text.append(letters[held >> heldBits & 31])
            }
        }
        if heldBits > 0 {
            text.append(letters[held << (5 - heldBits) & 31])
        }
        return text
    }

    init?(base32Text: String) {
        let letters = Data.base32Letters
        var bytes: [UInt8] = []
        var held = 0
        var heldBits = 0
        for letter in base32Text.uppercased() where letter != "=" && letter != " " {
            guard let value = letters.firstIndex(of: letter) else { return nil }
            held = (held << 5 | value) & 0xfff
            heldBits += 5
            if heldBits >= 8 {
                heldBits -= 8
                bytes.append(UInt8(held >> heldBits & 0xff))
            }
        }
        self.init(bytes)
    }
}

extension KeyedEncodingContainer {
    mutating func encodeWebSafe(_ data: Data, forKey key: Key) throws {
        try encode(data.webSafeText, forKey: key)
    }

    mutating func encodeWebSafeIfPresent(_ data: Data?, forKey key: Key) throws {
        try encodeIfPresent(data?.webSafeText, forKey: key)
    }

    mutating func encodeSeconds(_ date: Date, forKey key: Key) throws {
        try encode(Int64(date.timeIntervalSince1970), forKey: key)
    }

    mutating func encodeSecondsIfPresent(_ date: Date?, forKey key: Key) throws {
        try encodeIfPresent(date.map { Int64($0.timeIntervalSince1970) }, forKey: key)
    }
}

extension KeyedDecodingContainer {
    func decodeWebSafe(forKey key: Key) throws -> Data {
        let text = try decode(String.self, forKey: key)
        guard let data = Data(webSafeText: text) else {
            throw DecodingError.dataCorruptedError(forKey: key, in: self, debugDescription: "Not base 64.")
        }
        return data
    }

    func decodeWebSafeIfPresent(forKey key: Key) throws -> Data? {
        guard contains(key), try !decodeNil(forKey: key) else { return nil }
        return try decodeWebSafe(forKey: key)
    }

    func decodeSeconds(forKey key: Key) throws -> Date {
        Date(timeIntervalSince1970: try decode(Double.self, forKey: key))
    }

    func decodeSecondsIfPresent(forKey key: Key) throws -> Date? {
        try decodeIfPresent(Double.self, forKey: key).map { Date(timeIntervalSince1970: $0) }
    }
}
