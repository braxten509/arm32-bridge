// The password and verification code managers as SwiftUI's environment hands them out.
//
// Used by programs that keep the system's password list up to date, and by password apps.
// Uses the managers of the AuthenticationServices layer; this phone has no password manager.
//
// Main parts, in order: the window they would show over, credentials, verification codes, and the
// environment's values.

import Foundation
import SwiftUI
import UIKit

/// The window a system sheet would show over.
@MainActor private func shownWindow() -> UIWindow {
    let windows = UIApplication.shared.windows
    return windows.first { $0.isKeyWindow } ?? windows.first ?? UIWindow()
}

@MainActor public struct CredentialDataManager {
    nonisolated init() {}
}

extension CredentialDataManager {
    @MainActor public func save(
        password: ASPasswordCredential, for scope: ASAutoFillURLScope, title: String? = nil
    ) async throws {
        try await ASCredentialDataManager().save(
            password: password, for: scope, title: title, anchor: shownWindow())
    }
}

extension CredentialDataManager {
    @MainActor public func reportPublicKeyCredentialUpdate(
        relyingPartyIdentifier: String, userHandle: Data, newName: String
    ) async throws {
        try await ASCredentialDataManager().reportPublicKeyCredentialUpdate(
            relyingPartyIdentifier: relyingPartyIdentifier, userHandle: userHandle, newName: newName)
    }

    @MainActor public func reportUnknownPublicKeyCredential(
        relyingPartyIdentifier: String, credentialID: Data
    ) async throws {
        try await ASCredentialDataManager().reportUnknownPublicKeyCredential(
            relyingPartyIdentifier: relyingPartyIdentifier, credentialID: credentialID)
    }

    @MainActor public func reportAllAcceptedPublicKeyCredentials(
        relyingPartyIdentifier: String, userHandle: Data, acceptedCredentialIDs: [Data]
    ) async throws {
        try await ASCredentialDataManager().reportAllAcceptedPublicKeyCredentials(
            relyingPartyIdentifier: relyingPartyIdentifier, userHandle: userHandle,
            acceptedCredentialIDs: acceptedCredentialIDs)
    }

    @MainActor public func reportUnusedPasswordCredential(domain: String, userName: String) async throws {
        try await ASCredentialDataManager().reportUnusedPasswordCredential(domain: domain, userName: userName)
    }
}

extension CredentialDataManager: Sendable {}

@MainActor public struct DeliveredVerificationCodesManager {
    public typealias VerificationError = ASDeliveredVerificationCodesManager.VerificationError

    nonisolated init() {}

    @MainActor public func oneTimeCodes(
        preferredDuration: TimeInterval
    ) async throws -> some AsyncSequence<ASVerificationCode, any Error> {
        return try await ASDeliveredVerificationCodesManager().oneTimeCodes(
            preferredDuration: preferredDuration, anchor: shownWindow())
    }

    @MainActor public func consumeOneTimeCode(_ oneTimeCode: ASVerificationCode) async throws {
        try await ASDeliveredVerificationCodesManager().consumeOneTimeCode(oneTimeCode)
    }
}

extension DeliveredVerificationCodesManager {
    public typealias AccountRecordForSetUp = ASDeliveredVerificationCodesManager.AccountRecordForSetUp
    public typealias SetUpReason = ASDeliveredVerificationCodesManager.SetUpReason

    @MainActor public func presentAccountsToSetUp(
        _ accounts: [DeliveredVerificationCodesManager.AccountRecordForSetUp],
        reason: DeliveredVerificationCodesManager.SetUpReason
    ) async throws -> Bool {
        return try await ASDeliveredVerificationCodesManager().presentAccountsToSetUp(
            accounts, reason: reason, anchor: shownWindow())
    }
}

extension DeliveredVerificationCodesManager: Sendable {}

extension EnvironmentValues {
    public var credentialDataManager: CredentialDataManager { return CredentialDataManager() }

    public var deliveredVerificationCodesManager: DeliveredVerificationCodesManager {
        return DeliveredVerificationCodesManager()
    }

    public var credentialExportManager: ASCredentialExportManager {
        // The environment is read while views are made, on the main thread.
        return MainActor.assumeIsolated { ASCredentialExportManager(presentationAnchor: shownWindow()) }
    }

    public var credentialImportManager: ASCredentialImportManager { return ASCredentialImportManager() }
}
