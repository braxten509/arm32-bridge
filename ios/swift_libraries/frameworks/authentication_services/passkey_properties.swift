// Passkey extras on the system's requests and credentials, and initializers with Swift types.
//
// Used by games and by password manager parts that build or read passkey requests.
// Uses the extension values and attached values of this folder.
//
// Main parts, in order: large blob and key properties, credential and request initializers, and
// the identity store's list.

import Foundation

private let registrationKeyInput = AttachedValue<ASAuthorizationPublicKeyCredentialPRFRegistrationInput>()
private let assertionKeyInput = AttachedValue<ASAuthorizationPublicKeyCredentialPRFAssertionInput>()
private let securityRegistrationKeyInput = AttachedValue<ASAuthorizationPublicKeyCredentialPRFRegistrationInput>()
private let securityAssertionKeyInput = AttachedValue<ASAuthorizationPublicKeyCredentialPRFAssertionInput>()
private let registrationBlobInput = AttachedValue<ASAuthorizationPublicKeyCredentialLargeBlobRegistrationInput>()
private let assertionBlobInput = AttachedValue<ASAuthorizationPublicKeyCredentialLargeBlobAssertionInput>()
private let registrationKeyOutput = AttachedValue<ASAuthorizationPublicKeyCredentialPRFRegistrationOutput>()
private let assertionKeyOutput = AttachedValue<ASAuthorizationPublicKeyCredentialPRFAssertionOutput>()
private let registrationBlobOutput = AttachedValue<ASAuthorizationPublicKeyCredentialLargeBlobRegistrationOutput>()
private let assertionBlobOutput = AttachedValue<ASAuthorizationPublicKeyCredentialLargeBlobAssertionOutput>()
private let assertionCredentialOutput = AttachedValue<ASPasskeyAssertionCredentialExtensionOutput>()
private let registrationCredentialOutput = AttachedValue<ASPasskeyRegistrationCredentialExtensionOutput>()
private let requestExtensionInput = AttachedValue<ASPasskeyCredentialExtensionInput>()

extension ASAuthorizationPlatformPublicKeyCredentialRegistrationRequest {
    public var prf: ASAuthorizationPublicKeyCredentialPRFRegistrationInput? {
        get { registrationKeyInput.read(from: self) }
        set { registrationKeyInput.write(newValue, to: self) }
    }

    public var largeBlob: ASAuthorizationPublicKeyCredentialLargeBlobRegistrationInput? {
        get { registrationBlobInput.read(from: self) }
        set { registrationBlobInput.write(newValue, to: self) }
    }
}

extension ASAuthorizationPlatformPublicKeyCredentialAssertionRequest {
    public var prf: ASAuthorizationPublicKeyCredentialPRFAssertionInput? {
        get { assertionKeyInput.read(from: self) }
        set { assertionKeyInput.write(newValue, to: self) }
    }

    public var largeBlob: ASAuthorizationPublicKeyCredentialLargeBlobAssertionInput? {
        get { assertionBlobInput.read(from: self) }
        set { assertionBlobInput.write(newValue, to: self) }
    }
}

extension ASAuthorizationSecurityKeyPublicKeyCredentialRegistrationRequest {
    public var prf: ASAuthorizationPublicKeyCredentialPRFRegistrationInput? {
        get { securityRegistrationKeyInput.read(from: self) }
        set { securityRegistrationKeyInput.write(newValue, to: self) }
    }
}

extension ASAuthorizationSecurityKeyPublicKeyCredentialAssertionRequest {
    public var prf: ASAuthorizationPublicKeyCredentialPRFAssertionInput? {
        get { securityAssertionKeyInput.read(from: self) }
        set { securityAssertionKeyInput.write(newValue, to: self) }
    }
}

extension ASAuthorizationPlatformPublicKeyCredentialRegistration {
    public var prf: ASAuthorizationPublicKeyCredentialPRFRegistrationOutput? {
        registrationKeyOutput.read(from: self)
    }

    public var largeBlob: ASAuthorizationPublicKeyCredentialLargeBlobRegistrationOutput? {
        registrationBlobOutput.read(from: self)
    }
}

extension ASAuthorizationPlatformPublicKeyCredentialAssertion {
    public var prf: ASAuthorizationPublicKeyCredentialPRFAssertionOutput? {
        assertionKeyOutput.read(from: self)
    }

    public var largeBlob: ASAuthorizationPublicKeyCredentialLargeBlobAssertionOutput? {
        assertionBlobOutput.read(from: self)
    }
}

extension ASAuthorizationSecurityKeyPublicKeyCredentialRegistration {
    public var prf: ASAuthorizationPublicKeyCredentialPRFRegistrationOutput? {
        registrationKeyOutput.read(from: self)
    }
}

extension ASAuthorizationSecurityKeyPublicKeyCredentialAssertion {
    public var prf: ASAuthorizationPublicKeyCredentialPRFAssertionOutput? {
        assertionKeyOutput.read(from: self)
    }
}

extension ASPasskeyAssertionCredential {
    public convenience init(
        userHandle: Data, relyingParty: String, signature: Data, clientDataHash: Data, authenticatorData: Data,
        credentialID: Data, extensionOutput: ASPasskeyAssertionCredentialExtensionOutput?
    ) {
        self.init(
            userHandle: userHandle, relyingParty: relyingParty, signature: signature, clientDataHash: clientDataHash,
            authenticatorData: authenticatorData, credentialID: credentialID)
        assertionCredentialOutput.write(extensionOutput, to: self)
    }

    public var extensionOutput: ASPasskeyAssertionCredentialExtensionOutput? {
        get { assertionCredentialOutput.read(from: self) }
        set { assertionCredentialOutput.write(newValue, to: self) }
    }
}

extension ASPasskeyRegistrationCredential {
    public convenience init(
        relyingParty: String, clientDataHash: Data, credentialID: Data, attestationObject: Data,
        extensionOutput: ASPasskeyRegistrationCredentialExtensionOutput?
    ) {
        self.init(
            relyingParty: relyingParty, clientDataHash: clientDataHash, credentialID: credentialID,
            attestationObject: attestationObject)
        registrationCredentialOutput.write(extensionOutput, to: self)
    }

    public var extensionOutput: ASPasskeyRegistrationCredentialExtensionOutput? {
        get { registrationCredentialOutput.read(from: self) }
        set { registrationCredentialOutput.write(newValue, to: self) }
    }
}

extension ASPasskeyCredentialIdentity {
    public convenience init(
        relyingPartyIdentifier: String, userName: String, credentialID: Data, userHandle: Data,
        recordIdentifier: String? = nil
    ) {
        self.init(
            __relyingPartyIdentifier: relyingPartyIdentifier, userName: userName, credentialID: credentialID,
            userHandle: userHandle, recordIdentifier: recordIdentifier)
    }
}

extension ASPasskeyCredentialRequest {
    public convenience init(
        credentialIdentity: ASPasskeyCredentialIdentity, clientDataHash: Data,
        userVerificationPreference: ASAuthorizationPublicKeyCredentialUserVerificationPreference,
        supportedAlgorithms: [ASCOSEAlgorithmIdentifier]
    ) {
        self.init(
            __credentialIdentity: credentialIdentity, clientDataHash: clientDataHash,
            userVerificationPreference: userVerificationPreference,
            supportedAlgorithms: supportedAlgorithms.map { NSNumber(value: $0.rawValue) })
    }

    public convenience init(
        credentialIdentity: ASPasskeyCredentialIdentity, clientDataHash: Data,
        userVerificationPreference: ASAuthorizationPublicKeyCredentialUserVerificationPreference,
        supportedAlgorithms: [ASCOSEAlgorithmIdentifier],
        extensionInput: ASPasskeyRegistrationCredentialExtensionInput?
    ) {
        self.init(
            credentialIdentity: credentialIdentity, clientDataHash: clientDataHash,
            userVerificationPreference: userVerificationPreference, supportedAlgorithms: supportedAlgorithms)
        requestExtensionInput.write(extensionInput.map { .registration($0) }, to: self)
    }

    public convenience init(
        credentialIdentity: ASPasskeyCredentialIdentity, clientDataHash: Data,
        userVerificationPreference: ASAuthorizationPublicKeyCredentialUserVerificationPreference,
        supportedAlgorithms: [ASCOSEAlgorithmIdentifier],
        extensionInput: ASPasskeyAssertionCredentialExtensionInput?
    ) {
        self.init(
            credentialIdentity: credentialIdentity, clientDataHash: clientDataHash,
            userVerificationPreference: userVerificationPreference, supportedAlgorithms: supportedAlgorithms)
        requestExtensionInput.write(extensionInput.map { .assertion($0) }, to: self)
    }

    public var supportedAlgorithms: [ASCOSEAlgorithmIdentifier] {
        __supportedAlgorithms.map { ASCOSEAlgorithmIdentifier(rawValue: $0.intValue) }
    }

    public var extensionInput: ASPasskeyCredentialExtensionInput {
        requestExtensionInput.read(from: self) ?? .none
    }
}

extension ASPasskeyCredentialRequestParameters {
    public var extensionInput: ASPasskeyAssertionCredentialExtensionInput? {
        // Only the system hands extras to these parameters, and no system request reaches this phone.
        nil
    }
}

extension ASCredentialIdentityStore {
    public func credentialIdentities(
        forService serviceIdentifier: ASCredentialServiceIdentifier? = nil,
        credentialIdentityTypes: ASCredentialIdentityStore.IdentityTypes = []
    ) async -> [any ASCredentialIdentity] {
        // No app is a password provider here, so the store never holds an identity.
        []
    }
}
