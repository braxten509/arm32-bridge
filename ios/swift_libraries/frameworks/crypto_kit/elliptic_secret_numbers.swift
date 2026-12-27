// The secret half of a NIST curve key: making it, reading it, writing it, and using it.
//
// Used by the private keys of P-256, P-384 and P-521.
// Uses the shared storage for secret bytes and the curve calls of the shared cryptography code.
//
// Main parts, in order: making a key, reading the forms, writing them, signing, and agreeing.

import Foundation

struct CurveScalar: Sendable {
    let curve: NistCurve
    let secret: SymmetricKey
    let point: CurvePoint

    /// The point of a secret, or nil when the bytes are not a secret of this curve.
    private static func point(_ curve: NistCurve, _ secret: SymmetricKey) -> CurvePoint? {
        var coordinates = [UInt8](repeating: 0, count: 2 * curve.size)
        let status = secret.withUnsafeBytes { source in
            coordinates.withUnsafeMutableBytes { output in
                ellipticPublic(curve.width, source.baseAddress, output.baseAddress)
            }
        }
        return status == 0 ? CurvePoint(curve, unchecked: coordinates) : nil
    }

    init(_ curve: NistCurve, compactRepresentable: Bool) {
        while true {
            var candidate = [UInt8](randomBytes(count: curve.size))
            if curve.width == 521 {
                candidate[0] &= 1
            }
            let secret = candidate.withUnsafeBytes { SymmetricKey(data: $0) }
            candidate.withUnsafeMutableBytes { bytes in
                _ = clearBytes(bytes.baseAddress!, bytes.count, 0, bytes.count)
            }
            if let point = CurveScalar.point(curve, secret), !compactRepresentable || point.compact != nil {
                self.curve = curve
                self.secret = secret
                self.point = point
                return
            }
        }
    }

    init(_ curve: NistCurve, raw: some ContiguousBytes) throws {
        let secret = try raw.withUnsafeBytes { bytes in
            guard bytes.count == curve.size else { throw CryptoKitError.incorrectKeySize }
            return SymmetricKey(data: bytes)
        }
        guard let point = CurveScalar.point(curve, secret) else {
            throw CryptoKitError.underlyingCoreCryptoError(error: -7)
        }
        self.curve = curve
        self.secret = secret
        self.point = point
    }

    init(_ curve: NistCurve, x963: some ContiguousBytes) throws {
        let bytes = x963.withUnsafeBytes { Array($0) }
        guard bytes.count == 3 * curve.size + 1, bytes[0] == 4 else { throw CryptoKitError.incorrectParameterSize }
        try self.init(curve, raw: Array(bytes.suffix(curve.size)))
        guard point.coordinates.elementsEqual(bytes[1..<(2 * curve.size + 1)]) else {
            throw CryptoKitError.underlyingCoreCryptoError(error: -7)
        }
    }

    /// Reads the plain curve form of a secret, alone or wrapped in the form for any kind of key.
    init(_ curve: NistCurve, der: [UInt8]) throws {
        var reader = try DistinguishedReader.onlySequence(der)
        let version = try reader.number()
        if version.isEmpty {
            try curve.checkAlgorithm(&reader)
            var inner = try DistinguishedReader.onlySequence(Array(try reader.read(Distinguished.octetString)))
            guard try inner.number() == [1] else { throw CryptoKitASN1Error.invalidASN1Object }
            try self.init(curve, raw: Array(try inner.read(Distinguished.octetString)))
            return
        }
        guard version == [1] else { throw CryptoKitASN1Error.invalidASN1Object }
        let secret = Array(try reader.read(Distinguished.octetString))
        if reader.nextTag == 0xa0 {
            var named = DistinguishedReader(try reader.next().contents)
            guard Array(try named.read(Distinguished.objectIdentifier)) == curve.objectIdentifier else {
                throw CryptoKitASN1Error.invalidObjectIdentifier
            }
        }
        try self.init(curve, raw: secret)
    }

    init(_ curve: NistCurve, pem: String) throws {
        let document = try TextEnvelope.read(pem)
        guard document.label == "PRIVATE KEY" || document.label == "EC PRIVATE KEY" else {
            throw CryptoKitASN1Error.invalidPEMDocument
        }
        try self.init(curve, der: document.bytes)
    }

    var raw: Data { secret.withUnsafeBytes { Data($0) } }
    var x963: Data { point.x963 + raw }

    private var derBytes: [UInt8] {
        let bits: [UInt8] = [0, 4] + point.coordinates
        let height = Distinguished.field(Distinguished.bitString, bits)
        var inner = Distinguished.number([1])
        inner += Distinguished.field(Distinguished.octetString, Array(raw))
        inner += Distinguished.field(0xa1, height)
        var outer = Distinguished.number([0])
        outer += curve.algorithmField
        outer += Distinguished.field(
            Distinguished.octetString, Distinguished.field(Distinguished.sequence, inner)
        )
        return Distinguished.field(Distinguished.sequence, outer)
    }

    var der: Data { Data(derBytes) }
    var pem: String { TextEnvelope.write("PRIVATE KEY", derBytes) }

    func sign(_ digest: some ContiguousBytes) throws -> Data {
        var signature = Data(count: 2 * curve.size)
        let status = secret.withUnsafeBytes { key in
            digest.withUnsafeBytes { hashed in
                signature.withUnsafeMutableBytes { output in
                    ellipticSign(curve.width, key.baseAddress, hashed.baseAddress, hashed.count, output.baseAddress)
                }
            }
        }
        guard status == 0 else { throw CryptoKitError.underlyingCoreCryptoError(error: status) }
        return signature
    }

    func agree(_ other: CurvePoint) throws -> SharedSecret {
        try withUnsafeTemporaryAllocation(of: UInt8.self, capacity: curve.size) { output in
            let address = UnsafeMutableRawPointer(output.baseAddress!)
            defer { _ = clearBytes(address, curve.size, 0, curve.size) }
            let status = secret.withUnsafeBytes { key in
                other.coordinates.withUnsafeBytes { peer in
                    ellipticShared(curve.width, key.baseAddress, peer.baseAddress, address)
                }
            }
            guard status == 0 else { throw CryptoKitError.underlyingCoreCryptoError(error: status) }
            let bytes = UnsafeRawBufferPointer(start: address, count: curve.size)
            return SharedSecret(key: SymmetricKey(data: bytes))
        }
    }
}
