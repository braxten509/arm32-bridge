// The ML-KEM-1024 keys, which send a new secret that holds up against quantum computers.
//
// Used by games that agree on secrets with post-quantum keys.
// Uses the shared post-quantum calls.
//
// Main parts, in order: the public key, the private key, and the key used once.

import Foundation

public enum MLKEM1024: Sendable {}

extension MLKEM1024 {
    public struct PublicKey: KEMPublicKey, Sendable {
        let bytes: Data

        init(checked bytes: Data) { self.bytes = bytes }

        public init<Bytes: DataProtocol>(rawRepresentation: Bytes) throws {
            bytes = try LatticeEncapsulation.large.checkedPublicKey(rawRepresentation)
        }

        public var rawRepresentation: Data { bytes }

        public func encapsulate() throws -> KEM.EncapsulationResult {
            try LatticeEncapsulation.large.encapsulate(to: bytes)
        }
    }

    public struct PrivateKey: KEMPrivateKey {
        public typealias PublicKey = MLKEM1024.PublicKey

        private let key: SeededKey

        private init(seed: SymmetricKey) {
            key = SeededKey(seed: seed, publicBytes: LatticeEncapsulation.large.publicKey(seed: seed))
        }

        public static func generate() throws -> MLKEM1024.PrivateKey { try MLKEM1024.PrivateKey() }

        public init() throws {
            self.init(seed: SymmetricKey(size: SymmetricKeySize(bitCount: 8 * LatticeEncapsulation.seedCount)))
        }

        public init<Bytes: DataProtocol>(seedRepresentation: Bytes, publicKey: MLKEM1024.PublicKey?) throws {
            let seed = try SeededKey.checkedSeed(seedRepresentation, count: LatticeEncapsulation.seedCount)
            self.init(seed: seed)
            try key.check(publicBytes: publicKey?.bytes)
        }

        public var seedRepresentation: Data { key.seed.withUnsafeBytes { Data($0) } }

        public func decapsulate<Bytes: DataProtocol>(_ encapsulated: Bytes) throws -> SymmetricKey {
            try LatticeEncapsulation.large.decapsulate(encapsulated, seed: key.seed)
        }

        public var publicKey: MLKEM1024.PublicKey { MLKEM1024.PublicKey(checked: key.publicBytes) }

        public init<Bytes: DataProtocol>(integrityCheckedRepresentation: Bytes) throws {
            let parts = try SeededKey.split(integrityCheckedRepresentation, seedCount: LatticeEncapsulation.seedCount)
            try self.init(seedRepresentation: parts.seed, publicKey: nil)
            try key.check(hash: parts.hash)
        }

        public var integrityCheckedRepresentation: Data { key.integrityChecked }
    }

    public struct OneTimePrivateKey: KEMOneTimePrivateKey, ~Copyable {
        public typealias PublicKey = MLKEM1024.PublicKey

        private let key: MLKEM1024.PrivateKey

        public static func generate() throws -> MLKEM1024.OneTimePrivateKey { try MLKEM1024.OneTimePrivateKey() }

        public init() throws {
            key = try MLKEM1024.PrivateKey()
        }

        public consuming func decapsulate<Bytes: DataProtocol>(_ encapsulated: Bytes) throws -> SymmetricKey {
            try key.decapsulate(encapsulated)
        }

        public var publicKey: MLKEM1024.PublicKey { key.publicKey }
    }
}
