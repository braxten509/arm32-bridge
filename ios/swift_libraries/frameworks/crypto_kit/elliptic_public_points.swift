// The public half of a NIST curve key, in every form it can be written, and the forms of a signature.
//
// Used by the keys and signatures of P-256, P-384 and P-521.
// Uses the curve calls of the shared cryptography code.
//
// Main parts, in order: reading the forms, writing them, checking signatures, and signature forms.

import Foundation

struct CurvePoint: Sendable {
    let curve: NistCurve
    /// The horizontal place, then the height, each of the curve's size.
    let coordinates: [UInt8]

    init(_ curve: NistCurve, unchecked coordinates: [UInt8]) {
        self.curve = curve
        self.coordinates = coordinates
    }

    init(_ curve: NistCurve, raw: [UInt8]) throws {
        guard raw.count == 2 * curve.size else { throw CryptoKitError.incorrectParameterSize }
        guard raw.withUnsafeBytes({ ellipticCheck(curve.width, $0.baseAddress) }) == 0 else {
            throw CryptoKitError.underlyingCoreCryptoError(error: -7)
        }
        self.init(curve, unchecked: raw)
    }

    init(_ curve: NistCurve, x963: [UInt8]) throws {
        guard x963.count == 2 * curve.size + 1, x963[0] == 4 else { throw CryptoKitError.incorrectParameterSize }
        try self.init(curve, raw: Array(x963.dropFirst()))
    }

    private static func point(_ curve: NistCurve, horizontal: [UInt8], odd: Bool) throws -> [UInt8] {
        guard horizontal.count == curve.size else { throw CryptoKitError.incorrectParameterSize }
        var coordinates = [UInt8](repeating: 0, count: 2 * curve.size)
        let status = horizontal.withUnsafeBytes { source in
            coordinates.withUnsafeMutableBytes { output in
                ellipticDecompress(curve.width, source.baseAddress, odd ? 1 : 0, output.baseAddress)
            }
        }
        guard status == 0 else { throw CryptoKitError.underlyingCoreCryptoError(error: -7) }
        return coordinates
    }

    init(_ curve: NistCurve, compressed: [UInt8]) throws {
        guard compressed.count == curve.size + 1, compressed[0] == 2 || compressed[0] == 3 else {
            throw CryptoKitError.incorrectParameterSize
        }
        let found = try CurvePoint.point(curve, horizontal: Array(compressed.dropFirst()), odd: compressed[0] == 3)
        self.init(curve, unchecked: found)
    }

    init(_ curve: NistCurve, compact: [UInt8]) throws {
        var found = try CurvePoint.point(curve, horizontal: compact, odd: false)
        let height = Array(found.suffix(curve.size))
        if !curve.isCompact(height) {
            found = compact + curve.mirrored(height)
        }
        self.init(curve, unchecked: found)
    }

    init(_ curve: NistCurve, der: [UInt8]) throws {
        var reader = try DistinguishedReader.onlySequence(der)
        try curve.checkAlgorithm(&reader)
        let bits = try reader.read(Distinguished.bitString)
        try reader.finish()
        guard bits.first == 0 else { throw CryptoKitASN1Error.invalidASN1Object }
        let point = Array(bits.dropFirst())
        if point.count == curve.size + 1 {
            try self.init(curve, compressed: point)
        } else {
            try self.init(curve, x963: point)
        }
    }

    init(_ curve: NistCurve, pem: String) throws {
        let document = try TextEnvelope.read(pem)
        guard document.label == "PUBLIC KEY" else { throw CryptoKitASN1Error.invalidPEMDocument }
        try self.init(curve, der: document.bytes)
    }

    private var height: [UInt8] { Array(coordinates.suffix(curve.size)) }

    var raw: Data { Data(coordinates) }
    var x963: Data { Data([4] + coordinates) }

    var compressed: Data {
        Data([2 | (coordinates[coordinates.count - 1] & 1)] + coordinates.prefix(curve.size))
    }

    var compact: Data? {
        curve.isCompact(height) ? Data(coordinates.prefix(curve.size)) : nil
    }

    private var derBytes: [UInt8] {
        let bits: [UInt8] = [0, 4] + coordinates
        return Distinguished.field(
            Distinguished.sequence, curve.algorithmField + Distinguished.field(Distinguished.bitString, bits)
        )
    }

    var der: Data { Data(derBytes) }
    var pem: String { TextEnvelope.write("PUBLIC KEY", derBytes) }

    func verify(_ signature: Data, digest: some ContiguousBytes) -> Bool {
        guard signature.count == 2 * curve.size else { return false }
        return coordinates.withUnsafeBytes { point in
            digest.withUnsafeBytes { hashed in
                signature.withUnsafeBytes { signed in
                    ellipticVerify(curve.width, point.baseAddress, hashed.baseAddress, hashed.count, signed.baseAddress)
                        == 1
                }
            }
        }
    }
}

/// The two numbers of a signature, each of the curve's size, read from either of its forms.
enum CurveSignature {
    static func raw(_ curve: NistCurve, _ bytes: [UInt8]) throws -> Data {
        guard bytes.count == 2 * curve.size else { throw CryptoKitError.incorrectParameterSize }
        return Data(bytes)
    }

    static func der(_ curve: NistCurve, _ bytes: [UInt8]) throws -> Data {
        var reader = try DistinguishedReader.onlySequence(bytes)
        let first = try reader.number()
        let second = try reader.number()
        try reader.finish()
        guard let left = curve.padded(first), let right = curve.padded(second) else {
            throw CryptoKitError.incorrectParameterSize
        }
        return Data(left + right)
    }

    static func derForm(_ raw: Data) -> Data {
        let bytes = Array(raw)
        let half = bytes.count / 2
        var numbers = Distinguished.number(Array(bytes.prefix(half)))
        numbers += Distinguished.number(Array(bytes.dropFirst(half)))
        return Data(Distinguished.field(Distinguished.sequence, numbers))
    }
}
