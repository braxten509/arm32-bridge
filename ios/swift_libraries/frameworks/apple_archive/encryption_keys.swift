// Gives an encryption context its CryptoKit keys.
//
// Used by games that encrypt or sign archives with their own keys.
// Uses CryptoKit's key types; built only once that library is.
//
// Main parts, in order: symmetric keys and elliptic curve keys.

#if HAS_CRYPTO_KIT
import CryptoKit
import Foundation

extension ArchiveEncryptionContext {
    private func key(_ field: ContextField) -> SymmetricKey? {
        blob(field).map { SymmetricKey(data: $0) }
    }

    private func store(_ key: SymmetricKey?, in field: ContextField) throws {
        try setBlob(field, key.map { $0.withUnsafeBytes { Data($0) } })
    }

    public var symmetricKey: SymmetricKey? {
        get { key(.symmetricKey) }
        set(key) { try? store(key, in: .symmetricKey) }
    }

    public var signatureEncryptionKey: SymmetricKey? {
        get { key(.signatureEncryptionKey) }
        set(key) { try? store(key, in: .signatureEncryptionKey) }
    }

    public var mainKey: SymmetricKey? {
        get { key(.mainKey) }
        set(key) { try? store(key, in: .mainKey) }
    }

    public func generateSymmetricKey() throws -> SymmetricKey {
        try generate(.symmetricKey)
        guard let key = symmetricKey else { throw ArchiveError.invalidValue }
        return key
    }

    public func setSymmetricKey(_ key: SymmetricKey) throws {
        try store(key, in: .symmetricKey)
    }

    public func setSigningPublicKey(_ key: P256.Signing.PublicKey) throws {
        try setBlob(.signingPublicKey, key.x963Representation, form: 1)
    }

    public func setSigningPrivateKey(_ key: P256.Signing.PrivateKey) throws {
        try setBlob(.signingPrivateKey, key.x963Representation, form: 1)
    }

    public func setRecipientPublicKey(_ key: P256.KeyAgreement.PublicKey) throws {
        try setBlob(.recipientPublicKey, key.x963Representation, form: 1)
    }

    public func setRecipientPrivateKey(_ key: P256.KeyAgreement.PrivateKey) throws {
        try setBlob(.recipientPrivateKey, key.x963Representation, form: 1)
    }
}
#endif
