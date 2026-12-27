// The signed form of what the store sent, taken apart.
//
// Used by games that check a signature themselves.
// Uses CryptoKit's signature type.
//
// Main parts, in order: the signed text, then its parts for each of the three kinds of value.

import CryptoKit
import Foundation

/// A JSON Web Signature: header, payload and signature, each in base 64 for web addresses.
struct SignedToken {
    let text: String

    private func part(_ place: Int) -> Data {
        let parts = text.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.indices.contains(place) else { return Data() }
        var encoded = String(parts[place].map { $0 == "-" ? "+" : $0 == "_" ? "/" : $0 })
        encoded += String(repeating: "=", count: (4 - encoded.count % 4) % 4)
        return Data(base64Encoded: encoded) ?? Data()
    }

    var header: Data { part(0) }
    var payload: Data { part(1) }
    var signature: Data { part(2) }

    var signedBytes: Data {
        Data(text.split(separator: ".", omittingEmptySubsequences: false).prefix(2).joined(separator: ".").utf8)
    }

    var ecdsaSignature: P256.Signing.ECDSASignature {
        // The store only sends tokens whose signature has the right length.
        try! P256.Signing.ECDSASignature(rawRepresentation: signature)
    }
}

extension VerificationResult where SignedType == AppTransaction {
    private var signed: SignedToken { SignedToken(text: unsafePayloadValue.signedToken) }

    public var jwsRepresentation: String { signed.text }

    public var headerData: Data { signed.header }

    public var payloadData: Data { signed.payload }

    public var signatureData: Data { signed.signature }

    public var signature: P256.Signing.ECDSASignature { signed.ecdsaSignature }

    public var signedData: Data { signed.signedBytes }

    public var signedDate: Date { unsafePayloadValue.signedDate }

    public var deviceVerification: Data { unsafePayloadValue.deviceVerification }

    public var deviceVerificationNonce: UUID { unsafePayloadValue.deviceVerificationNonce }
}

extension VerificationResult where SignedType == Transaction {
    private var signed: SignedToken { SignedToken(text: unsafePayloadValue.signedToken) }

    public var jwsRepresentation: String { signed.text }

    public var headerData: Data { signed.header }

    public var payloadData: Data { signed.payload }

    public var signatureData: Data { signed.signature }

    public var signature: P256.Signing.ECDSASignature { signed.ecdsaSignature }

    public var signedData: Data { signed.signedBytes }

    public var signedDate: Date { unsafePayloadValue.signedDate }

    public var deviceVerification: Data { unsafePayloadValue.deviceVerification }

    public var deviceVerificationNonce: UUID { unsafePayloadValue.deviceVerificationNonce }
}

extension VerificationResult where SignedType == Product.SubscriptionInfo.RenewalInfo {
    private var signed: SignedToken { SignedToken(text: unsafePayloadValue.signedToken) }

    public var jwsRepresentation: String { signed.text }

    public var headerData: Data { signed.header }

    public var payloadData: Data { signed.payload }

    public var signatureData: Data { signed.signature }

    public var signature: P256.Signing.ECDSASignature { signed.ecdsaSignature }

    public var signedData: Data { signed.signedBytes }

    public var signedDate: Date { unsafePayloadValue.signedDate }

    public var deviceVerification: Data { unsafePayloadValue.deviceVerification }

    public var deviceVerificationNonce: UUID { unsafePayloadValue.deviceVerificationNonce }
}
