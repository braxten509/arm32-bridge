// The ML-DSA-87 keys, whose signatures hold up against quantum computers.
//
// Used by games that sign messages with post-quantum keys.
// Uses the shared post-quantum calls.
//
// Main parts, in order: the public key and the private key.

import Foundation

public enum MLDSA87: Sendable {}

extension MLDSA87 {
    public struct PublicKey: Sendable {
        let bytes: Data

        init(checked bytes: Data) { self.bytes = bytes }

        public init<Bytes: DataProtocol>(rawRepresentation: Bytes) throws {
            let data = Data(rawRepresentation)
            guard data.count == LatticeSigner.large.publicCount else { throw CryptoKitError.incorrectKeySize }
            bytes = data
        }

        public var rawRepresentation: Data { bytes }

        public func isValidSignature<Signature: DataProtocol, Bytes: DataProtocol>(
            _ signature: Signature, for data: Bytes
        ) -> Bool {
            LatticeSigner.large.verify(signature, of: data, context: Data(), key: bytes)
        }

        public func isValidSignature<Signature: DataProtocol, Bytes: DataProtocol, Context: DataProtocol>(
            _ signature: Signature, for data: Bytes, context: Context
        ) -> Bool {
            LatticeSigner.large.verify(signature, of: data, context: context, key: bytes)
        }
    }

    public struct PrivateKey: Sendable {
        private let key: SeededKey

        private init(seed: SymmetricKey) {
            key = SeededKey(seed: seed, publicBytes: LatticeSigner.large.publicKey(seed: seed))
        }

        public init() throws {
            self.init(seed: SymmetricKey(size: .bits256))
        }

        public init<Bytes: DataProtocol>(seedRepresentation: Bytes, publicKey: MLDSA87.PublicKey?) throws {
            self.init(seed: try SeededKey.checkedSeed(seedRepresentation, count: LatticeSigner.seedCount))
            try key.check(publicBytes: publicKey?.bytes)
        }

        public var seedRepresentation: Data { key.seed.withUnsafeBytes { Data($0) } }

        public func signature<Bytes: DataProtocol>(for data: Bytes) throws -> Data {
            try LatticeSigner.large.sign(data, context: Data(), seed: key.seed)
        }

        public func signature<Bytes: DataProtocol, Context: DataProtocol>(
            for data: Bytes, context: Context
        ) throws -> Data {
            try LatticeSigner.large.sign(data, context: context, seed: key.seed)
        }

        public var publicKey: MLDSA87.PublicKey { MLDSA87.PublicKey(checked: key.publicBytes) }

        public init<Bytes: DataProtocol>(integrityCheckedRepresentation: Bytes) throws {
            let parts = try SeededKey.split(integrityCheckedRepresentation, seedCount: LatticeSigner.seedCount)
            try self.init(seedRepresentation: parts.seed, publicKey: nil)
            try key.check(hash: parts.hash)
        }

        public var integrityCheckedRepresentation: Data { key.integrityChecked }
    }
}
