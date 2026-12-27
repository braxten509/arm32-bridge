// The Japanese identity card pass: its two identities, certificates, signatures and errors.
//
// Used by apps that sign with a card stored in Wallet.
// Uses no hardware: this phone holds no such card, so reading one fails as resource not available.
//
// Main parts, in order: the contents, what an identity can do, both identities, and errors.

@_exported import PassKit
import Foundation
import LocalAuthentication

public struct JPKIPassContents {
    public protocol Identity {
        associatedtype IdentityType: JPKIPassContents.Identity
        var authenticationTriesRemaining: Int { get async throws }
        func certificate(
            using request: JPKIPassContents.AuthenticationRequest<Self.IdentityType>
        ) async throws -> JPKIPassContents.Certificate<Self.IdentityType>
        func signature(
            for data: Data, using request: JPKIPassContents.AuthenticationRequest<Self.IdentityType>
        ) async throws -> JPKIPassContents.Signature<Self.IdentityType>
        func signature(
            for data: [Data], using request: JPKIPassContents.AuthenticationRequest<Self.IdentityType>
        ) async throws -> [JPKIPassContents.Signature<Self.IdentityType>]
    }

    public struct Certificate<IdentityType> where IdentityType: JPKIPassContents.Identity {
        public let data: Data
    }

    public struct Signature<IdentityType> where IdentityType: JPKIPassContents.Identity {
        public let signatureData: Data
        public let certificate: JPKIPassContents.Certificate<IdentityType>
    }

    public struct AuthenticationRequest<IdentityType> where IdentityType: JPKIPassContents.Identity {
        let secret: String?
    }

    public enum Error: Swift.Error {
        case appNotForeground
        case invalidInput
        case biometricUnavailable
        case biometricAuthenticationFailed(laError: LAError)
        case incorrectUserAuthentication
        case userAuthenticationFailed(remainingRetryAttempts: Int)
        case resourceNotAvailable
        case unknownError
    }

    public struct UserIdentity: JPKIPassContents.Identity {
        public typealias IdentityType = JPKIPassContents.UserIdentity

        public enum AuthenticationType {
            case pin(String)
            case systemBiometric
        }

        public var authenticationTriesRemaining: Int {
            get async throws { throw JPKIPassContents.Error.resourceNotAvailable }
        }

        public func certificate(
            using request: JPKIPassContents.AuthenticationRequest<JPKIPassContents.UserIdentity>
        ) async throws -> JPKIPassContents.Certificate<JPKIPassContents.UserIdentity> {
            throw JPKIPassContents.Error.resourceNotAvailable
        }

        public func signature(
            for data: Data, using request: JPKIPassContents.AuthenticationRequest<JPKIPassContents.UserIdentity>
        ) async throws -> JPKIPassContents.Signature<JPKIPassContents.UserIdentity> {
            throw JPKIPassContents.Error.resourceNotAvailable
        }

        public func signature(
            for data: [Data], using request: JPKIPassContents.AuthenticationRequest<JPKIPassContents.UserIdentity>
        ) async throws -> [JPKIPassContents.Signature<JPKIPassContents.UserIdentity>] {
            throw JPKIPassContents.Error.resourceNotAvailable
        }

        public func changePIN(from oldValue: String, to newValue: String) async throws {
            throw JPKIPassContents.Error.resourceNotAvailable
        }
    }

    public struct SigningIdentity: JPKIPassContents.Identity {
        public typealias IdentityType = JPKIPassContents.SigningIdentity

        public enum AuthenticationType {
            case password(String)
        }

        public var authenticationTriesRemaining: Int {
            get async throws { throw JPKIPassContents.Error.resourceNotAvailable }
        }

        public func certificate(
            using request: JPKIPassContents.AuthenticationRequest<JPKIPassContents.SigningIdentity>
        ) async throws -> JPKIPassContents.Certificate<JPKIPassContents.SigningIdentity> {
            throw JPKIPassContents.Error.resourceNotAvailable
        }

        public func signature(
            for data: Data, using request: JPKIPassContents.AuthenticationRequest<JPKIPassContents.SigningIdentity>
        ) async throws -> JPKIPassContents.Signature<JPKIPassContents.SigningIdentity> {
            throw JPKIPassContents.Error.resourceNotAvailable
        }

        public func signature(
            for data: [Data], using request: JPKIPassContents.AuthenticationRequest<JPKIPassContents.SigningIdentity>
        ) async throws -> [JPKIPassContents.Signature<JPKIPassContents.SigningIdentity>] {
            throw JPKIPassContents.Error.resourceNotAvailable
        }

        public func changePassword(from oldValue: String, to newValue: String) async throws {
            throw JPKIPassContents.Error.resourceNotAvailable
        }
    }

    public let userIdentity: JPKIPassContents.UserIdentity?
    public let signingIdentity: JPKIPassContents.SigningIdentity?

    public init(_ pass: PKPass) async throws {
        throw JPKIPassContents.Error.resourceNotAvailable
    }
}

extension JPKIPassContents.AuthenticationRequest where IdentityType == JPKIPassContents.UserIdentity {
    public init(type: JPKIPassContents.UserIdentity.AuthenticationType) {
        switch type {
        case .pin(let pin): secret = pin
        case .systemBiometric: secret = nil
        }
    }
}

extension JPKIPassContents.AuthenticationRequest where IdentityType == JPKIPassContents.SigningIdentity {
    public init(type: JPKIPassContents.SigningIdentity.AuthenticationType) {
        switch type {
        case .password(let password): secret = password
        }
    }
}
