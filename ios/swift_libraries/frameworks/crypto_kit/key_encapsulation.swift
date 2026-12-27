// What every way of sending a new secret to a public key has in common.
//
// Used by the ML-KEM and X-Wing keys and by HPKE.
// Uses the shared symmetric key.
//
// Main parts, in order: the result, the errors, and the key protocols.

import Foundation

public enum KEM: Sendable {
    public struct EncapsulationResult: Sendable {
        public let sharedSecret: SymmetricKey
        public let encapsulated: Data

        public init(sharedSecret: SymmetricKey, encapsulated: Data) {
            self.sharedSecret = sharedSecret
            self.encapsulated = encapsulated
        }
    }
}

extension KEM {
    public enum Errors: Error {
        case publicKeyMismatchDuringInitialization
        case invalidSeed
    }
}

extension KEM.Errors: Equatable {}
extension KEM.Errors: Hashable {}

@preconcurrency public protocol KEMPublicKey: Sendable {
    func encapsulate() throws -> KEM.EncapsulationResult
}

@preconcurrency public protocol KEMPrivateKey: Sendable {
    associatedtype PublicKey: KEMPublicKey
    static func generate() throws -> Self
    func decapsulate(_ encapsulated: Data) throws -> SymmetricKey
    var publicKey: PublicKey { get }
}

@preconcurrency public protocol KEMOneTimePrivateKey: Sendable, ~Copyable {
    associatedtype PublicKey: KEMPublicKey
    static func generate() throws -> Self
    consuming func decapsulate(_ encapsulated: Data) throws -> SymmetricKey
    var publicKey: PublicKey { get }
}

public struct CorecryptoCurveType {}

@available(*, unavailable)
extension CorecryptoCurveType: Sendable {}
