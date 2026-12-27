// Preserves the distinction between verified and unverified data.
//
// Used by games that read signed store values.
// Uses the stored verification error when a caller asks for a trusted value.
//
// Main parts, in order: verification outcomes, errors, and conformances.

import Foundation

@frozen public enum VerificationResult<SignedType> {
    case unverified(SignedType, VerificationError)
    case verified(SignedType)

    public var payloadValue: SignedType {
        get throws {
            switch self {
            case .verified(let payload): return payload
            case .unverified(_, let error): throw error
            }
        }
    }

    public var unsafePayloadValue: SignedType {
        switch self {
        case .unverified(let payload, _), .verified(let payload): return payload
        }
    }

    public enum VerificationError: Error {
        case revokedCertificate
        case invalidCertificateChain
        case invalidDeviceVerification
        case invalidEncoding
        case invalidSignature
        case missingRequiredProperties
    }
}

extension VerificationResult.VerificationError: Equatable {}
extension VerificationResult.VerificationError: Hashable {}

extension VerificationResult: Equatable where SignedType: Equatable {}
extension VerificationResult: Hashable where SignedType: Hashable {}
extension VerificationResult: Sendable where SignedType: Sendable {}

extension VerificationResult: CustomDebugStringConvertible where SignedType: CustomDebugStringConvertible {
    public var debugDescription: String {
        switch self {
        case .unverified(let payload, let error): return "unverified(\(payload.debugDescription), \(error))"
        case .verified(let payload): return "verified(\(payload.debugDescription))"
        }
    }
}

extension VerificationResult.VerificationError: LocalizedError {
    public var errorDescription: String? {
        switch self {
        case .revokedCertificate: return "The signing certificate was revoked."
        case .invalidCertificateChain: return "The certificate chain could not be verified."
        case .invalidDeviceVerification: return "The signed data could not be verified for this device."
        case .invalidEncoding: return "The signed data could not be decoded."
        case .invalidSignature: return "The signature does not match the signed data."
        case .missingRequiredProperties: return "The signed data is missing required fields."
        }
    }

    public var failureReason: String? { nil }
    public var recoverySuggestion: String? { nil }
}
