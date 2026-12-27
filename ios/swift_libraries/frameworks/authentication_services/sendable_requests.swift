// Lets the system's sign-in objects cross between tasks.
//
// Used by games that sign in from async code.
// Uses only the system's classes.
//
// Main parts, in order: results and providers, then requests and credentials.

import Foundation

extension ASAuthorization: @unchecked Sendable {}
extension ASAuthorizationAppleIDCredential: @unchecked Sendable {}
extension ASAuthorizationAppleIDProvider: @unchecked Sendable {}
extension ASAuthorizationPasswordProvider: @unchecked Sendable {}
extension ASAuthorizationSingleSignOnCredential: @unchecked Sendable {}
extension ASAuthorizationSingleSignOnProvider: @unchecked Sendable {}
extension ASAuthorizationPlatformPublicKeyCredentialProvider: @unchecked Sendable {}
extension ASAuthorizationSecurityKeyPublicKeyCredentialProvider: @unchecked Sendable {}

extension ASAuthorizationRequest: @unchecked Sendable {}
extension ASAuthorizationOpenIDRequest: @unchecked Sendable {}
extension ASAuthorizationAppleIDRequest: @unchecked Sendable {}
extension ASAuthorizationPasswordRequest: @unchecked Sendable {}
extension ASAuthorizationSingleSignOnRequest: @unchecked Sendable {}
extension ASAuthorizationPlatformPublicKeyCredentialAssertion: @unchecked Sendable {}
extension ASAuthorizationPlatformPublicKeyCredentialAssertionRequest: @unchecked Sendable {}
extension ASAuthorizationPlatformPublicKeyCredentialDescriptor: @unchecked Sendable {}
extension ASAuthorizationPlatformPublicKeyCredentialRegistration: @unchecked Sendable {}
extension ASAuthorizationPlatformPublicKeyCredentialRegistrationRequest: @unchecked Sendable {}
extension ASAuthorizationPublicKeyCredentialParameters: @unchecked Sendable {}
extension ASAuthorizationSecurityKeyPublicKeyCredentialAssertion: @unchecked Sendable {}
extension ASAuthorizationSecurityKeyPublicKeyCredentialAssertionRequest: @unchecked Sendable {}
extension ASAuthorizationSecurityKeyPublicKeyCredentialDescriptor: @unchecked Sendable {}
extension ASAuthorizationSecurityKeyPublicKeyCredentialRegistration: @unchecked Sendable {}
extension ASAuthorizationSecurityKeyPublicKeyCredentialRegistrationRequest: @unchecked Sendable {}
