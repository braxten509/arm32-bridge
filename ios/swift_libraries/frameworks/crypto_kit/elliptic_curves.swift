// The three NIST curves and the shared cryptography code's calls on them.
//
// Used by the P-256, P-384 and P-521 keys.
// Uses the Rust backend for the curve arithmetic, which takes the same time for every secret.
//
// Main parts, in order: C calls, the curves, and whole numbers of a curve's size.

import Foundation

@_silgen_name("gamebridge_crypto_ec_public")
func ellipticPublic(_ curve: UInt32, _ secret: UnsafeRawPointer?, _ point: UnsafeMutableRawPointer?) -> Int32

@_silgen_name("gamebridge_crypto_ec_check_public")
func ellipticCheck(_ curve: UInt32, _ point: UnsafeRawPointer?) -> Int32

@_silgen_name("gamebridge_crypto_ec_decompress")
func ellipticDecompress(
    _ curve: UInt32, _ horizontal: UnsafeRawPointer?, _ odd: UInt32, _ point: UnsafeMutableRawPointer?
) -> Int32

@_silgen_name("gamebridge_crypto_ec_shared")
func ellipticShared(
    _ curve: UInt32, _ secret: UnsafeRawPointer?, _ point: UnsafeRawPointer?, _ output: UnsafeMutableRawPointer?
) -> Int32

@_silgen_name("gamebridge_crypto_ec_sign")
func ellipticSign(
    _ curve: UInt32, _ secret: UnsafeRawPointer?, _ digest: UnsafeRawPointer?, _ digestCount: Int,
    _ signature: UnsafeMutableRawPointer?
) -> Int32

@_silgen_name("gamebridge_crypto_ec_verify")
func ellipticVerify(
    _ curve: UInt32, _ point: UnsafeRawPointer?, _ digest: UnsafeRawPointer?, _ digestCount: Int,
    _ signature: UnsafeRawPointer?
) -> Int32

struct NistCurve: Sendable {
    let width: UInt32
    /// Bytes of one coordinate, and of a secret.
    let size: Int
    let objectIdentifier: [UInt8]
    let prime: [UInt8]

    static let bits256 = NistCurve(
        width: 256, size: 32, objectIdentifier: [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07],
        prime: [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 1] + [UInt8](repeating: 0, count: 12)
            + [UInt8](repeating: 0xff, count: 12)
    )
    static let bits384 = NistCurve(
        width: 384, size: 48, objectIdentifier: [0x2b, 0x81, 0x04, 0x00, 0x22],
        prime: [UInt8](repeating: 0xff, count: 31) + [0xfe, 0xff, 0xff, 0xff, 0xff]
            + [UInt8](repeating: 0, count: 8) + [UInt8](repeating: 0xff, count: 4)
    )
    static let bits521 = NistCurve(
        width: 521, size: 66, objectIdentifier: [0x2b, 0x81, 0x04, 0x00, 0x23],
        prime: [0x01] + [UInt8](repeating: 0xff, count: 65)
    )

    /// The object identifier that says "a key on an elliptic curve".
    static let publicKeyIdentifier: [UInt8] = [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01]

    var algorithmField: [UInt8] {
        Distinguished.field(
            Distinguished.sequence,
            Distinguished.field(Distinguished.objectIdentifier, NistCurve.publicKeyIdentifier)
                + Distinguished.field(Distinguished.objectIdentifier, objectIdentifier)
        )
    }

    func checkAlgorithm(_ reader: inout DistinguishedReader) throws {
        var algorithm = DistinguishedReader(try reader.read(Distinguished.sequence))
        let kind = try algorithm.read(Distinguished.objectIdentifier)
        let curve = try algorithm.read(Distinguished.objectIdentifier)
        try algorithm.finish()
        guard Array(kind) == NistCurve.publicKeyIdentifier, Array(curve) == objectIdentifier else {
            throw CryptoKitASN1Error.invalidObjectIdentifier
        }
    }

    /// The other height of a point with the same horizontal place: the prime less `height`.
    func mirrored(_ height: [UInt8]) -> [UInt8] {
        var result = [UInt8](repeating: 0, count: size)
        var borrow = 0
        for place in (0..<size).reversed() {
            let difference = Int(prime[place]) - Int(height[place]) - borrow
            borrow = difference < 0 ? 1 : 0
            result[place] = UInt8(truncatingIfNeeded: difference)
        }
        return result
    }

    /// Whether `height` is the smaller of the two, which the compact form stands for.
    func isCompact(_ height: [UInt8]) -> Bool {
        height.lexicographicallyPrecedes(mirrored(height))
    }

    /// A number padded to a coordinate's size, or nil when it is too large for it.
    func padded(_ digits: [UInt8]) -> [UInt8]? {
        digits.count > size ? nil : [UInt8](repeating: 0, count: size - digits.count) + digits
    }
}
