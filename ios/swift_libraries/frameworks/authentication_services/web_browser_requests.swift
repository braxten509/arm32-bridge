// Passkey requests a web browser makes for a website, and the passkeys it may list.
//
// Used by browser apps.
// Uses the attached values of this folder and the system's passkey providers.
//
// Main parts, in order: what the website sent, platform and security key providers, and the list.

import Foundation

private let requestClientData = AttachedValue<ASPublicKeyCredentialClientData>()

public struct ASPublicKeyCredentialClientData: Sendable {
    public enum CrossOriginValue: Sendable {
        case crossOrigin
        case sameOriginWithAncestors
    }

    public var challenge: Data
    public var origin: String
    public var topOrigin: String?
    public var crossOrigin: ASPublicKeyCredentialClientData.CrossOriginValue?

    public init(
        challenge: Data, origin: String, topOrigin: String? = nil,
        crossOrigin: ASPublicKeyCredentialClientData.CrossOriginValue? = nil
    ) {
        self.challenge = challenge
        self.origin = origin
        self.topOrigin = topOrigin
        self.crossOrigin = crossOrigin
    }
}

public protocol ASAuthorizationWebBrowserPlatformPublicKeyCredentialProvider {
    func createCredentialRegistrationRequest(
        clientData: ASPublicKeyCredentialClientData, name: String, userID: Data
    ) -> ASAuthorizationPlatformPublicKeyCredentialRegistrationRequest
    func createCredentialRegistrationRequest(
        clientData: ASPublicKeyCredentialClientData, name: String, userID: Data,
        requestStyle: ASAuthorizationPlatformPublicKeyCredentialRegistrationRequest.RequestStyle
    ) -> ASAuthorizationPlatformPublicKeyCredentialRegistrationRequest
    func createCredentialAssertionRequest(
        clientData: ASPublicKeyCredentialClientData
    ) -> ASAuthorizationPlatformPublicKeyCredentialAssertionRequest
}

extension ASAuthorizationPlatformPublicKeyCredentialProvider:
    ASAuthorizationWebBrowserPlatformPublicKeyCredentialProvider {
    public func createCredentialRegistrationRequest(
        clientData: ASPublicKeyCredentialClientData, name: String, userID: Data
    ) -> ASAuthorizationPlatformPublicKeyCredentialRegistrationRequest {
        let request = createCredentialRegistrationRequest(challenge: clientData.challenge, name: name, userID: userID)
        requestClientData.write(clientData, to: request)
        return request
    }

    public func createCredentialAssertionRequest(
        clientData: ASPublicKeyCredentialClientData
    ) -> ASAuthorizationPlatformPublicKeyCredentialAssertionRequest {
        let request = createCredentialAssertionRequest(challenge: clientData.challenge)
        requestClientData.write(clientData, to: request)
        return request
    }

    public func createCredentialRegistrationRequest(
        clientData: ASPublicKeyCredentialClientData, name: String, userID: Data,
        requestStyle: ASAuthorizationPlatformPublicKeyCredentialRegistrationRequest.RequestStyle
    ) -> ASAuthorizationPlatformPublicKeyCredentialRegistrationRequest {
        let request = createCredentialRegistrationRequest(clientData: clientData, name: name, userID: userID)
        request.requestStyle = requestStyle
        return request
    }
}

public protocol ASAuthorizationWebBrowserSecurityKeyPublicKeyCredentialProvider {
    func createCredentialRegistrationRequest(
        clientData: ASPublicKeyCredentialClientData, displayName: String, name: String, userID: Data
    ) -> ASAuthorizationSecurityKeyPublicKeyCredentialRegistrationRequest
    func createCredentialAssertionRequest(
        clientData: ASPublicKeyCredentialClientData
    ) -> ASAuthorizationSecurityKeyPublicKeyCredentialAssertionRequest
}

extension ASAuthorizationSecurityKeyPublicKeyCredentialProvider:
    ASAuthorizationWebBrowserSecurityKeyPublicKeyCredentialProvider {
    public func createCredentialRegistrationRequest(
        clientData: ASPublicKeyCredentialClientData, displayName: String, name: String, userID: Data
    ) -> ASAuthorizationSecurityKeyPublicKeyCredentialRegistrationRequest {
        let request = createCredentialRegistrationRequest(
            challenge: clientData.challenge, displayName: displayName, name: name, userID: userID)
        requestClientData.write(clientData, to: request)
        return request
    }

    public func createCredentialAssertionRequest(
        clientData: ASPublicKeyCredentialClientData
    ) -> ASAuthorizationSecurityKeyPublicKeyCredentialAssertionRequest {
        let request = createCredentialAssertionRequest(challenge: clientData.challenge)
        requestClientData.write(clientData, to: request)
        return request
    }
}

extension ASAuthorizationWebBrowserSecurityKeyPublicKeyCredentialAssertionRequest {
    public var clientData: ASPublicKeyCredentialClientData? {
        requestClientData.read(from: self)
    }
}

extension ASAuthorizationWebBrowserSecurityKeyPublicKeyCredentialRegistrationRequest {
    public var clientData: ASPublicKeyCredentialClientData? {
        requestClientData.read(from: self)
    }
}

public struct ASAuthorizationWebBrowserPlatformPublicKeyCredential: Sendable {
    public let name: String
    public let customTitle: String
    public let relyingParty: String
    public let credentialID: Data
    public let userHandle: Data
    public let providerName: String
}

extension ASAuthorizationWebBrowserPublicKeyCredentialManager {
    public func platformCredentials(
        forRelyingParty relyingParty: String
    ) async -> [ASAuthorizationWebBrowserPlatformPublicKeyCredential] {
        // No passkey is stored on this phone.
        []
    }
}
