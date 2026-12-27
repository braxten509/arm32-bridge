// The P-521 keys for signatures and key agreement, and its signatures.
//
// Used by games that sign messages or agree on a secret on the P-521 curve.
// Uses the shared curve points, secret numbers and encodings.
//
// Main parts, in order: signing keys, signatures, using them, and agreement keys.

import Foundation

public enum P521: Sendable {}

extension P521 {
    public enum Signing: Sendable {
        public struct PublicKey: Sendable {
            let point: CurvePoint

            init(point: CurvePoint) { self.point = point }

            public init<Bytes: ContiguousBytes>(rawRepresentation: Bytes) throws {
                point = try CurvePoint(.bits521, raw: rawRepresentation.withUnsafeBytes { buffer in Array(buffer) })
            }

            public init<Bytes: ContiguousBytes>(compactRepresentation: Bytes) throws {
                point = try CurvePoint(
                    .bits521, compact: compactRepresentation.withUnsafeBytes { buffer in Array(buffer) }
                )
            }

            public init<Bytes: ContiguousBytes>(x963Representation: Bytes) throws {
                point = try CurvePoint(.bits521, x963: x963Representation.withUnsafeBytes { buffer in Array(buffer) })
            }

            public init<Bytes: ContiguousBytes>(compressedRepresentation: Bytes) throws {
                let bytes = compressedRepresentation.withUnsafeBytes { buffer in Array(buffer) }
                point = try CurvePoint(.bits521, compressed: bytes)
            }

            public init(pemRepresentation: String) throws {
                point = try CurvePoint(.bits521, pem: pemRepresentation)
            }

            public init<Bytes: RandomAccessCollection>(derRepresentation: Bytes) throws where Bytes.Element == UInt8 {
                point = try CurvePoint(.bits521, der: Array(derRepresentation))
            }

            public var compactRepresentation: Data? { point.compact }
            public var rawRepresentation: Data { point.raw }
            public var x963Representation: Data { point.x963 }
            public var compressedRepresentation: Data { point.compressed }
            public var derRepresentation: Data { point.der }
            public var pemRepresentation: String { point.pem }
        }

        public struct PrivateKey: Sendable {
            let scalar: CurveScalar

            public init(compactRepresentable: Bool = true) {
                scalar = CurveScalar(.bits521, compactRepresentable: compactRepresentable)
            }

            public init<Bytes: ContiguousBytes>(x963Representation: Bytes) throws {
                scalar = try CurveScalar(.bits521, x963: x963Representation)
            }

            public init<Bytes: ContiguousBytes>(rawRepresentation: Bytes) throws {
                scalar = try CurveScalar(.bits521, raw: rawRepresentation)
            }

            public init(pemRepresentation: String) throws {
                scalar = try CurveScalar(.bits521, pem: pemRepresentation)
            }

            public init<Bytes: RandomAccessCollection>(derRepresentation: Bytes) throws where Bytes.Element == UInt8 {
                scalar = try CurveScalar(.bits521, der: Array(derRepresentation))
            }

            public var publicKey: PublicKey { PublicKey(point: scalar.point) }
            public var rawRepresentation: Data { scalar.raw }
            public var x963Representation: Data { scalar.x963 }
            public var derRepresentation: Data { scalar.der }
            public var pemRepresentation: String { scalar.pem }
        }

        public struct ECDSASignature: ContiguousBytes, Sendable {
            public var rawRepresentation: Data

            init(checked: Data) { rawRepresentation = checked }

            public init<Bytes: DataProtocol>(rawRepresentation: Bytes) throws {
                self.rawRepresentation = try CurveSignature.raw(.bits521, Array(rawRepresentation))
            }

            public init<Bytes: DataProtocol>(derRepresentation: Bytes) throws {
                rawRepresentation = try CurveSignature.der(.bits521, Array(derRepresentation))
            }

            public func withUnsafeBytes<Result>(
                _ body: (UnsafeRawBufferPointer) throws -> Result
            ) rethrows -> Result {
                try rawRepresentation.withUnsafeBytes(body)
            }

            public var derRepresentation: Data { CurveSignature.derForm(rawRepresentation) }
        }
    }
}

extension P521.Signing.PrivateKey {
    public func signature<Hashed: Digest>(for digest: Hashed) throws -> P521.Signing.ECDSASignature {
        P521.Signing.ECDSASignature(checked: try scalar.sign(digest))
    }

    public func signature<Bytes: DataProtocol>(for data: Bytes) throws -> P521.Signing.ECDSASignature {
        try signature(for: SHA512.hash(data: data))
    }
}

extension P521.Signing.PublicKey {
    public func isValidSignature<Hashed: Digest>(
        _ signature: P521.Signing.ECDSASignature, for digest: Hashed
    ) -> Bool {
        point.verify(signature.rawRepresentation, digest: digest)
    }

    public func isValidSignature<Bytes: DataProtocol>(
        _ signature: P521.Signing.ECDSASignature, for data: Bytes
    ) -> Bool {
        isValidSignature(signature, for: SHA512.hash(data: data))
    }
}

extension P521 {
    public enum KeyAgreement: Sendable {
        public struct PublicKey: Sendable {
            let point: CurvePoint

            init(point: CurvePoint) { self.point = point }

            public init<Bytes: ContiguousBytes>(rawRepresentation: Bytes) throws {
                point = try CurvePoint(.bits521, raw: rawRepresentation.withUnsafeBytes { buffer in Array(buffer) })
            }

            public init<Bytes: ContiguousBytes>(compactRepresentation: Bytes) throws {
                point = try CurvePoint(
                    .bits521, compact: compactRepresentation.withUnsafeBytes { buffer in Array(buffer) }
                )
            }

            public init<Bytes: ContiguousBytes>(x963Representation: Bytes) throws {
                point = try CurvePoint(.bits521, x963: x963Representation.withUnsafeBytes { buffer in Array(buffer) })
            }

            public init<Bytes: ContiguousBytes>(compressedRepresentation: Bytes) throws {
                let bytes = compressedRepresentation.withUnsafeBytes { buffer in Array(buffer) }
                point = try CurvePoint(.bits521, compressed: bytes)
            }

            public init(pemRepresentation: String) throws {
                point = try CurvePoint(.bits521, pem: pemRepresentation)
            }

            public init<Bytes: RandomAccessCollection>(derRepresentation: Bytes) throws where Bytes.Element == UInt8 {
                point = try CurvePoint(.bits521, der: Array(derRepresentation))
            }

            public var compactRepresentation: Data? { point.compact }
            public var rawRepresentation: Data { point.raw }
            public var x963Representation: Data { point.x963 }
            public var compressedRepresentation: Data { point.compressed }
            public var derRepresentation: Data { point.der }
            public var pemRepresentation: String { point.pem }
        }

        public struct PrivateKey: Sendable {
            let scalar: CurveScalar

            public init(compactRepresentable: Bool = true) {
                scalar = CurveScalar(.bits521, compactRepresentable: compactRepresentable)
            }

            public init<Bytes: ContiguousBytes>(x963Representation: Bytes) throws {
                scalar = try CurveScalar(.bits521, x963: x963Representation)
            }

            public init<Bytes: ContiguousBytes>(rawRepresentation: Bytes) throws {
                scalar = try CurveScalar(.bits521, raw: rawRepresentation)
            }

            public init(pemRepresentation: String) throws {
                scalar = try CurveScalar(.bits521, pem: pemRepresentation)
            }

            public init<Bytes: RandomAccessCollection>(derRepresentation: Bytes) throws where Bytes.Element == UInt8 {
                scalar = try CurveScalar(.bits521, der: Array(derRepresentation))
            }

            public var publicKey: PublicKey { PublicKey(point: scalar.point) }
            public var rawRepresentation: Data { scalar.raw }
            public var x963Representation: Data { scalar.x963 }
            public var derRepresentation: Data { scalar.der }
            public var pemRepresentation: String { scalar.pem }
        }
    }
}

extension P521.KeyAgreement.PrivateKey: DiffieHellmanKeyAgreement {
    public typealias PublicKey = P521.KeyAgreement.PublicKey

    public func sharedSecretFromKeyAgreement(
        with publicKeyShare: P521.KeyAgreement.PublicKey
    ) throws -> SharedSecret {
        try scalar.agree(publicKeyShare.point)
    }
}
