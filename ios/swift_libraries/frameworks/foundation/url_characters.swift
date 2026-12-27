// Which characters each part of a web address may hold, and writing a byte as two hexadecimal digits.
//
// Used by: the open source URL templates. Uses: nothing.
// Taken from `URLParser.swift` of the open source swift-foundation (Apache 2.0), whose other parts the bridge doesn't
// use.
// Main parts, in order: `hexToAscii` and `URLComponentAllowedMask`.

internal func hexToAscii(_ hex: UInt8) -> UInt8 {
    switch hex {
    case 0x0: return UInt8(ascii: "0")
    case 0x1: return UInt8(ascii: "1")
    case 0x2: return UInt8(ascii: "2")
    case 0x3: return UInt8(ascii: "3")
    case 0x4: return UInt8(ascii: "4")
    case 0x5: return UInt8(ascii: "5")
    case 0x6: return UInt8(ascii: "6")
    case 0x7: return UInt8(ascii: "7")
    case 0x8: return UInt8(ascii: "8")
    case 0x9: return UInt8(ascii: "9")
    case 0xA: return UInt8(ascii: "A")
    case 0xB: return UInt8(ascii: "B")
    case 0xC: return UInt8(ascii: "C")
    case 0xD: return UInt8(ascii: "D")
    case 0xE: return UInt8(ascii: "E")
    case 0xF: return UInt8(ascii: "F")
    default: fatalError("Invalid hex digit: \(hex)")
    }
}

internal struct URLComponentAllowedMask: RawRepresentable {
    let rawValue: UInt128

    static let scheme           = Self(rawValue: 0x07fffffe07fffffe03ff680000000000)

    // user and password use the same allowed character set.
    static let user             = Self(rawValue: 0x47fffffe87fffffe2bff7fd200000000)
    static let password         = Self(rawValue: 0x47fffffe87fffffe2bff7fd200000000)

    // hostIPvFuture is the user/password set + ":"
    static let hostIPvFuture    = Self(rawValue: 0x47fffffe87fffffe2fff7fd200000000)

    static let host             = Self(rawValue: 0x47fffffe87fffffe2bff7fd200000000)
    static let hostZoneID       = Self(rawValue: 0x47fffffe87fffffe03ff600000000000)
    static let path             = Self(rawValue: 0x47fffffe87ffffff2fffffd200000000)
    static let pathFirstSegment = Self(rawValue: 0x47fffffe87ffffff2bffffd200000000)

    // query and fragment use the same allowed character set.
    static let query            = Self(rawValue: 0x47fffffe87ffffffafffffd200000000)
    static let fragment         = Self(rawValue: 0x47fffffe87ffffffafffffd200000000)

    static let queryItem        = Self(rawValue: 0x47fffffe87ffffff8fffff9200000000)

    // `unreserved` character set from RFC 3986.
    static let unreserved       = Self(rawValue: 0x47fffffe87fffffe03ff600000000000)

    // `unreserved` + `reserved` character sets from RFC 3986.
    static let anyValid         = Self(rawValue: 0x47fffffeafffffffafffffda00000000)

    func contains(_ codeUnit: UInt8) -> Bool {
        return codeUnit < 128 && ((rawValue & (UInt128(1) &<< codeUnit)) != 0)
    }
}
