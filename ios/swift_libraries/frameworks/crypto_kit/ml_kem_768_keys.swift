// The ML-KEM-768 keys, which send a new secret that holds up against quantum computers.
//
// Used by games that agree on secrets with post-quantum keys.
// Uses the shared post-quantum calls.
//
// Main parts, in order: the public key, the private key, and the key used once.

import Foundation

public enum MLKEM768: Sendable {}

extension MLKEM768 {
    public struct PublicKey: KEMPublicKey, Sendable {
        let bytes: Data

        init(checked bytes: Data) { self.bytes = bytes }

        public init<Bytes: DataProtocol>(rawRepresentation: Bytes) throws {
            bytes = try LatticeEncapsulation.medium.checkedPublicKey(rawRepresentation)
        }

        public var rawRepresentation: Data { bytes }

        public func encapsulate() throws -> KEM.EncapsulationResult {
            try LatticeEncapsulation.medium.encapsulate(to: bytes)
        }
    }

    public struct PrivateKey: KEMPrivateKey {
        public typealias PublicKey = MLKEM768.PublicKey

        private let key: SeededKey

        private init(seed: SymmetricKey) {
            key = SeededKey(seed: seed, publicBytes: LatticeEncapsulation.medium.publicKey(seed: seed))
        }

        public static func generate() throws -> MLKEM768.PrivateKey { try MLKEM768.PrivateKey() }

        public init() throws {
            self.init(seed: SymmetricKey(size: SymmetricKeySize(bitCount: 8 * LatticeEncapsulation.seedCount)))
        }

        public init<Bytes: DataProtocol>(seedRepresentation: Bytes, publicKey: MLKEM768.PublicKey?) throws {
            let seed = try SeededKey.checkedSeed(seedRepresentation, count: LatticeEncapsulation.seedCount)
            self.init(seed: seed)
            try key.check(publicBytes: publicKey?.bytes)
        }

        public var seedRepresentation: Data { key.seed.withUnsafeBytes { Data($0) } }

        public func decapsulate<Bytes: DataProtocol>(_ encapsulated: Bytes) throws -> SymmetricKey {
            try LatticeEncapsulation.medium.decapsulate(encapsulated, seed: key.seed)
        }

        public var publicKey: MLKEM768.PublicKey { MLKEM768.PublicKey(checked: key.publicBytes) }

        public init<Bytes: DataProtocol>(integrityCheckedRepresentation: Bytes) throws {
            let parts = try SeededKey.split(integrityCheckedRepresentation, seedCount: LatticeEncapsulation.seedCount)
            try self.init(seedRepresentation: parts.seed, publicKey: nil)
            try key.check(hash: parts.hash)
        }

        public var integrityCheckedRepresentation: Data { key.integrityChecked }
    }

    public struct OneTimePrivateKey: KEMOneTimePrivateKey, ~Copyable {
        public typealias PublicKey = MLKEM768.PublicKey

        private let key: MLKEM768.PrivateKey

        public static func generate() throws -> MLKEM768.OneTimePrivateKey { try MLKEM768.OneTimePrivateKey() }

        public init() throws {
            key = try MLKEM768.PrivateKey()
        }

        public consuming func decapsulate<Bytes: DataProtocol>(_ encapsulated: Bytes) throws -> SymmetricKey {
            try key.decapsulate(encapsulated)
        }

        public var publicKey: MLKEM768.PublicKey { key.publicKey }
    }
}
