// Newer calls of older types: rich text from Markdown, saved lists and tables, identifiers, dates and decimals.
//
// Used by: apps directly, and code of the interface that is built into apps. Uses: the Markdown reader and
// NSKeyedUnarchiver.
// Main parts, in order: NSAttributedString, NSKeyedUnarchiver, UUID, Date, URLError, String, Bundle, and decimal
// arithmetic.

import Darwin

extension NSAttributedString {
    public convenience init(
        contentsOf url: URL, options: AttributedString.MarkdownParsingOptions = .init(), baseURL: URL? = nil
    ) throws {
        self.init(try AttributedString(contentsOf: url, options: options, baseURL: baseURL))
    }

    public convenience init(
        markdown: Data, options: AttributedString.MarkdownParsingOptions = .init(), baseURL: URL? = nil
    ) throws {
        self.init(try AttributedString(markdown: markdown, options: options, baseURL: baseURL))
    }

    public convenience init(
        markdown: String, options: AttributedString.MarkdownParsingOptions = .init(), baseURL: URL? = nil
    ) throws {
        self.init(try AttributedString(markdown: markdown, options: options, baseURL: baseURL))
    }
}

extension NSKeyedUnarchiver {
    @nonobjc
    public static func unarchivedArrayOfObjects<DecodedObject>(
        ofClass cls: DecodedObject.Type, from data: Data
    ) throws -> [DecodedObject]?
    where DecodedObject : NSObject, DecodedObject : NSSecureCoding {
        try unarchivedArrayOfObjects(ofClasses: [cls], from: data) as? [DecodedObject]
    }

    @nonobjc
    public static func unarchivedArrayOfObjects(ofClasses classes: [AnyClass], from data: Data) throws -> [Any]? {
        try unarchivedObject(ofClasses: [NSArray.self] + classes, from: data) as? [Any]
    }

    @nonobjc
    public static func unarchivedDictionary<DecodedKey, DecodedObject>(
        ofKeyClass keyClass: DecodedKey.Type, objectClass: DecodedObject.Type, from data: Data
    ) throws -> [DecodedKey : DecodedObject]?
    where DecodedKey : NSObject, DecodedKey : NSCopying, DecodedKey : NSSecureCoding, DecodedObject : NSObject,
    DecodedObject : NSSecureCoding {
        try unarchivedDictionary(
            keysOfClasses: [keyClass], objectsOfClasses: [objectClass], from: data
        ) as? [DecodedKey : DecodedObject]
    }

    @nonobjc
    public static func unarchivedDictionary(
        keysOfClasses keyClasses: [AnyClass], objectsOfClasses objectClasses: [AnyClass], from data: Data
    ) throws -> [AnyHashable : Any]? {
        try unarchivedObject(
            ofClasses: [NSDictionary.self] + keyClasses + objectClasses, from: data
        ) as? [AnyHashable : Any]
    }
}

extension UUID : Comparable {
    public static func < (lhs: UUID, rhs: UUID) -> Bool {
        withUnsafeBytes(of: lhs.uuid) { first in
            withUnsafeBytes(of: rhs.uuid) { second in first.lexicographicallyPrecedes(second) }
        }
    }

    /// A new identifier (version 4) made from the numbers of a generator.
    public static func random(using generator: inout some RandomNumberGenerator) -> UUID {
        var halves = (generator.next() as UInt64, generator.next() as UInt64)
        return withUnsafeMutableBytes(of: &halves) { bytes in
            bytes[6] = bytes[6] & 0x0F | 0x40
            bytes[8] = bytes[8] & 0x3F | 0x80
            return UUID(uuid: bytes.loadUnaligned(as: uuid_t.self))
        }
    }
}

extension Date : Strideable {
    @_disfavoredOverload public static func <= (lhs: Date, rhs: Date) -> Bool { !(rhs < lhs) }
    @_disfavoredOverload public static func >= (lhs: Date, rhs: Date) -> Bool { !(lhs < rhs) }
}

extension URLError {
    /// What an upload that stopped can go on from.
    public var uploadTaskResumeData: Data? { errorUserInfo["NSURLSessionUploadTaskResumeData"] as? Data }
}

extension String {
    public func data(using encoding: String.Encoding, allowLossyConversion: Bool = false) -> Data? {
        self[...].data(using: encoding, allowLossyConversion: allowLossyConversion)
    }
}

extension Bundle {
    /// The bundle that the program file mapped at `__dsoHandle` belongs to.
    @usableFromInline
    convenience init?(__dsoHandle: UnsafeRawPointer) {
        var found = Dl_info()
        guard dladdr(__dsoHandle, &found) != 0 else { return nil }
        let folder = URL(
            fileURLWithPath: String(cString: found.dli_fname)
        ).resolvingSymlinksInPath().deletingLastPathComponent()
        self.init(url: folder)
    }
}

// MARK: Decimal arithmetic for code that is built into apps

private typealias Place = UnsafeMutablePointer<Decimal>
private typealias Number = UnsafePointer<Decimal>

@_silgen_name("NSDecimalAdd") private func plainAdd(_: Place, _: Number, _: Number, _: UInt) -> UInt

@usableFromInline
func NSDecimalAdd(
    _ result: UnsafeMutablePointer<Decimal>, _ leftOperand: UnsafePointer<Decimal>,
    _ rightOperand: UnsafePointer<Decimal>,
    _ roundingMode: NSDecimalNumber.RoundingMode
) -> NSDecimalNumber.CalculationError {
    .init(rawValue: plainAdd(result, leftOperand, rightOperand, roundingMode.rawValue)) ?? .noError
}

@_silgen_name("NSDecimalSubtract") private func plainSubtract(_: Place, _: Number, _: Number, _: UInt) -> UInt

@usableFromInline
func NSDecimalSubtract(
    _ result: UnsafeMutablePointer<Decimal>, _ leftOperand: UnsafePointer<Decimal>,
    _ rightOperand: UnsafePointer<Decimal>,
    _ roundingMode: NSDecimalNumber.RoundingMode
) -> NSDecimalNumber.CalculationError {
    .init(rawValue: plainSubtract(result, leftOperand, rightOperand, roundingMode.rawValue)) ?? .noError
}

@_silgen_name("NSDecimalMultiply") private func plainMultiply(_: Place, _: Number, _: Number, _: UInt) -> UInt

@usableFromInline
func NSDecimalMultiply(
    _ result: UnsafeMutablePointer<Decimal>, _ leftOperand: UnsafePointer<Decimal>,
    _ rightOperand: UnsafePointer<Decimal>,
    _ roundingMode: NSDecimalNumber.RoundingMode
) -> NSDecimalNumber.CalculationError {
    .init(rawValue: plainMultiply(result, leftOperand, rightOperand, roundingMode.rawValue)) ?? .noError
}

@_silgen_name("NSDecimalDivide") private func plainDivide(_: Place, _: Number, _: Number, _: UInt) -> UInt

@usableFromInline
func NSDecimalDivide(
    _ result: UnsafeMutablePointer<Decimal>, _ leftOperand: UnsafePointer<Decimal>,
    _ rightOperand: UnsafePointer<Decimal>,
    _ roundingMode: NSDecimalNumber.RoundingMode
) -> NSDecimalNumber.CalculationError {
    .init(rawValue: plainDivide(result, leftOperand, rightOperand, roundingMode.rawValue)) ?? .noError
}

@_silgen_name("NSDecimalPower") private func plainPower(_: Place, _: Number, _: Int, _: UInt) -> UInt

@usableFromInline
func NSDecimalPower(
    _ result: UnsafeMutablePointer<Decimal>, _ number: UnsafePointer<Decimal>, _ power: Int,
    _ roundingMode: NSDecimalNumber.RoundingMode
) -> NSDecimalNumber.CalculationError {
    .init(rawValue: plainPower(result, number, power, roundingMode.rawValue)) ?? .noError
}

@_silgen_name("NSDecimalMultiplyByPowerOf10") private func plainMultiplyByPowerOf10(
    _: Place, _: Number, _: Int16, _: UInt
) -> UInt

@usableFromInline
func NSDecimalMultiplyByPowerOf10(
    _ result: UnsafeMutablePointer<Decimal>, _ number: UnsafePointer<Decimal>, _ power: Int16,
    _ roundingMode: NSDecimalNumber.RoundingMode
) -> NSDecimalNumber.CalculationError {
    .init(rawValue: plainMultiplyByPowerOf10(result, number, power, roundingMode.rawValue)) ?? .noError
}

@_silgen_name("NSDecimalCompare") private func plainCompare(_: Number, _: Number) -> Int

@usableFromInline
func NSDecimalCompare(
    _ leftOperand: UnsafePointer<Decimal>, _ rightOperand: UnsafePointer<Decimal>
) -> ComparisonResult {
    ComparisonResult(rawValue: plainCompare(leftOperand, rightOperand)) ?? .orderedSame
}

@_silgen_name("NSDecimalRound") private func plainRound(_: Place, _: Number, _: Int, _: UInt)

@usableFromInline
func NSDecimalRound(
    _ result: UnsafeMutablePointer<Decimal>, _ number: UnsafePointer<Decimal>, _ scale: Int,
    _ roundingMode: NSDecimalNumber.RoundingMode
) {
    plainRound(result, number, scale, roundingMode.rawValue)
}

@_silgen_name("NSDecimalNormalize") private func plainNormalize(_: Place, _: Place, _: UInt) -> UInt

@usableFromInline
func NSDecimalNormalize(
    _ number1: UnsafeMutablePointer<Decimal>, _ number2: UnsafeMutablePointer<Decimal>,
    _ roundingMode: NSDecimalNumber.RoundingMode
) -> NSDecimalNumber.CalculationError {
    .init(rawValue: plainNormalize(number1, number2, roundingMode.rawValue)) ?? .noError
}

@_silgen_name("NSDecimalCompact") private func plainCompact(_: Place)

@usableFromInline
func NSDecimalCompact(_ number: UnsafeMutablePointer<Decimal>) { plainCompact(number) }

@_silgen_name("NSDecimalString") private func plainText(_: Number, _: AnyObject?) -> Unmanaged<NSString>

@usableFromInline
func NSDecimalString(_ dcm: UnsafePointer<Decimal>, _ locale: Any?) -> String {
    plainText(dcm, locale.map { $0 as AnyObject }).takeUnretainedValue() as String
}
