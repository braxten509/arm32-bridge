// One-time verification codes delivered to a password provider app.
//
// Used by apps that fill codes for other apps.
// Uses the system's service identifiers. No app is a password provider here, so each call says so.
//
// Main parts, in order: a code, the errors, and the manager.

import Foundation

public struct ASVerificationCode: Sendable, Equatable, Identifiable, Codable {
    public var id: UUID
    public var code: String
    public var timestamp: Date
    public var domain: String?
    public var embeddedDomains: [String]

    public init(
        code: String, timestamp: Date, domain: String? = nil, embeddedDomains: [String] = [], id: UUID = UUID()
    ) {
        self.code = code
        self.timestamp = timestamp
        self.domain = domain
        self.embeddedDomains = embeddedDomains
        self.id = id
    }
}

public class ASDeliveredVerificationCodesManager {
    public struct VerificationError: CustomNSError {
        public enum Code: Int, Hashable, Sendable {
            case failed
            case userPermissionDenied
            case appIsNotEnabledCredentialProvider

            public static func ~= (
                pattern: ASDeliveredVerificationCodesManager.VerificationError.Code, value: any Error
            ) -> Bool {
                (value as? ASDeliveredVerificationCodesManager.VerificationError)?.code == pattern
            }
        }

        public let code: ASDeliveredVerificationCodesManager.VerificationError.Code
        public let errorUserInfo: [String: Any]

        public init(
            _ code: ASDeliveredVerificationCodesManager.VerificationError.Code, userInfo: [String: Any] = [:]
        ) {
            self.code = code
            errorUserInfo = userInfo
        }

        public static var errorDomain: String {
            "ASDeliveredVerificationCodesManager.VerificationError"
        }

        public var errorCode: Int {
            code.rawValue
        }
    }

    public struct AccountRecordForSetUp: Sendable, Equatable {
        public enum ContactMethod: Sendable, Hashable {
            case email(String)
        }

        public var contactMethod: ASDeliveredVerificationCodesManager.AccountRecordForSetUp.ContactMethod
        public var user: String?
        public var serviceIdentifier: ASCredentialServiceIdentifier

        public init(
            contactMethod: ASDeliveredVerificationCodesManager.AccountRecordForSetUp.ContactMethod, user: String?,
            serviceIdentifier: ASCredentialServiceIdentifier
        ) {
            self.contactMethod = contactMethod
            self.user = user
            self.serviceIdentifier = serviceIdentifier
        }
    }

    public enum SetUpReason: Sendable {
        case signIn
        case passwordChange
    }

    public init() {}

    private func refuseUnlessEnabled() throws {
        throw VerificationError(.appIsNotEnabledCredentialProvider)
    }

    public func oneTimeCodes(
        preferredDuration: TimeInterval, anchor: ASPresentationAnchor
    ) async throws -> some AsyncSequence<ASVerificationCode, any Error> {
        try refuseUnlessEnabled()
        return AsyncThrowingStream<ASVerificationCode, any Error> { $0.finish() }
    }

    public func consumeOneTimeCode(_ oneTimeCode: ASVerificationCode) async throws {
        try refuseUnlessEnabled()
    }

    public func presentAccountsToSetUp(
        _ accounts: [ASDeliveredVerificationCodesManager.AccountRecordForSetUp],
        reason: ASDeliveredVerificationCodesManager.SetUpReason, anchor: ASPresentationAnchor
    ) async throws -> Bool {
        try refuseUnlessEnabled()
        return false
    }
}

extension ASDeliveredVerificationCodesManager.VerificationError {
    public static var failed: ASDeliveredVerificationCodesManager.VerificationError.Code {
        .failed
    }

    public static var userPermissionDenied: ASDeliveredVerificationCodesManager.VerificationError.Code {
        .userPermissionDenied
    }

    public static var appIsNotEnabledCredentialProvider: ASDeliveredVerificationCodesManager.VerificationError.Code {
        .appIsNotEnabledCredentialProvider
    }
}
