// Making an account with a passkey: the request, the credential it yields and the provider.
//
// Used by games that offer one-tap account creation.
// Uses the system's authorization request and passkey registration classes.
//
// Main parts, in order: contact identifiers, the request, the credential, and the provider.

import Foundation

public struct ASPhoneNumberIdentifier: Sendable {
    public var value: String
}

public struct ASEmailIdentifier: Sendable {
    public var value: String
}

public enum ASContactIdentifier: Sendable {
    case phoneNumber(ASPhoneNumberIdentifier)
    case email(ASEmailIdentifier)
}

public enum ASContactIdentifierRequest: Sendable {
    case phoneNumber
    case email
}

extension ASContactIdentifierRequest: Codable {}

public class ASAuthorizationAccountCreationPlatformPublicKeyCredentialRequest: ASAuthorizationRequest, Codable,
    @unchecked Sendable {
    private enum CodingKeys: String, CodingKey {
        case acceptedContactIdentifiers
        case shouldRequestName
        case relyingPartyIdentifier
        case challenge
        case userID
    }

    public final let acceptedContactIdentifiers: [ASContactIdentifierRequest]
    public final let shouldRequestName: Bool
    public final let relyingPartyIdentifier: String
    public final let challenge: Data
    public final let userID: Data

    init(
        acceptedContactIdentifiers: [ASContactIdentifierRequest], shouldRequestName: Bool,
        relyingPartyIdentifier: String, challenge: Data, userID: Data
    ) {
        self.acceptedContactIdentifiers = acceptedContactIdentifiers
        self.shouldRequestName = shouldRequestName
        self.relyingPartyIdentifier = relyingPartyIdentifier
        self.challenge = challenge
        self.userID = userID
        // The base class hides its plain initializer; its coder one asks nothing of an empty coder.
        super.init(coder: NSCoder())!
    }

    public required init?(coder: NSCoder) {
        guard let identifier = coder.decodeObject(forKey: "relyingPartyIdentifier") as? String,
              let challenge = coder.decodeObject(forKey: "challenge") as? Data,
              let userID = coder.decodeObject(forKey: "userID") as? Data
        else { return nil }
        let names = coder.decodeObject(forKey: "acceptedContactIdentifiers") as? [String] ?? []
        acceptedContactIdentifiers = names.map { $0 == "email" ? .email : .phoneNumber }
        shouldRequestName = coder.decodeBool(forKey: "shouldRequestName")
        relyingPartyIdentifier = identifier
        self.challenge = challenge
        self.userID = userID
        super.init(coder: coder)
    }

    @objc public override dynamic func encode(with coder: NSCoder) {
        super.encode(with: coder)
        let names = acceptedContactIdentifiers.map { $0 == .email ? "email" : "phoneNumber" }
        coder.encode(names as NSArray, forKey: "acceptedContactIdentifiers")
        coder.encode(shouldRequestName, forKey: "shouldRequestName")
        coder.encode(relyingPartyIdentifier as NSString, forKey: "relyingPartyIdentifier")
        coder.encode(challenge as NSData, forKey: "challenge")
        coder.encode(userID as NSData, forKey: "userID")
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(acceptedContactIdentifiers, forKey: .acceptedContactIdentifiers)
        try container.encode(shouldRequestName, forKey: .shouldRequestName)
        try container.encode(relyingPartyIdentifier, forKey: .relyingPartyIdentifier)
        try container.encode(challenge, forKey: .challenge)
        try container.encode(userID, forKey: .userID)
    }

    public required init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        acceptedContactIdentifiers = try container.decode(
            [ASContactIdentifierRequest].self, forKey: .acceptedContactIdentifiers)
        shouldRequestName = try container.decode(Bool.self, forKey: .shouldRequestName)
        relyingPartyIdentifier = try container.decode(String.self, forKey: .relyingPartyIdentifier)
        challenge = try container.decode(Data.self, forKey: .challenge)
        userID = try container.decode(Data.self, forKey: .userID)
        super.init(coder: NSCoder())!
    }
}

public class ASAuthorizationAccountCreationPlatformPublicKeyCredential: NSObject, ASAuthorizationCredential,
    @unchecked Sendable {
    @objc public static let supportsSecureCoding: Bool = true

    public var name: PersonNameComponents?
    public var credentialRegistration: ASAuthorizationPlatformPublicKeyCredentialRegistration
    private let identifier: ASContactIdentifier

    public var contactIdentifier: ASContactIdentifier {
        identifier
    }

    private init(
        name: PersonNameComponents?, identifier: ASContactIdentifier,
        registration: ASAuthorizationPlatformPublicKeyCredentialRegistration
    ) {
        self.name = name
        self.identifier = identifier
        credentialRegistration = registration
        super.init()
    }

    @objc public func copy(with zone: NSZone? = nil) -> Any {
        ASAuthorizationAccountCreationPlatformPublicKeyCredential(
            name: name, identifier: identifier, registration: credentialRegistration)
    }

    @objc public func encode(with coder: NSCoder) {
        if let name {
            coder.encode(name as NSPersonNameComponents, forKey: "name")
        }
        switch identifier {
        case .phoneNumber(let phone):
            coder.encode(phone.value as NSString, forKey: "phoneNumber")
        case .email(let email):
            coder.encode(email.value as NSString, forKey: "email")
        }
        coder.encode(credentialRegistration, forKey: "credentialRegistration")
    }

    @objc public required convenience init?(coder: NSCoder) {
        let decoded = coder.decodeObject(forKey: "credentialRegistration")
        guard let registration = decoded as? ASAuthorizationPlatformPublicKeyCredentialRegistration else { return nil }
        let identifier: ASContactIdentifier
        if let email = coder.decodeObject(forKey: "email") as? String {
            identifier = .email(ASEmailIdentifier(value: email))
        } else if let phone = coder.decodeObject(forKey: "phoneNumber") as? String {
            identifier = .phoneNumber(ASPhoneNumberIdentifier(value: phone))
        } else {
            return nil
        }
        let name = coder.decodeObject(forKey: "name") as? PersonNameComponents
        self.init(name: name, identifier: identifier, registration: registration)
    }
}

public class ASAuthorizationAccountCreationProvider: NSObject, ASAuthorizationProvider {
    @objc public override dynamic init() {
        super.init()
    }

    public func createPlatformPublicKeyCredentialRegistrationRequest(
        acceptedContactIdentifiers: [ASContactIdentifierRequest], shouldRequestName: Bool,
        relyingPartyIdentifier: String, challenge: Data, userID: Data
    ) -> ASAuthorizationAccountCreationPlatformPublicKeyCredentialRequest {
        let request = ASAuthorizationAccountCreationPlatformPublicKeyCredentialRequest(
            acceptedContactIdentifiers: acceptedContactIdentifiers, shouldRequestName: shouldRequestName,
            relyingPartyIdentifier: relyingPartyIdentifier, challenge: challenge, userID: userID)
        let selector = NSSelectorFromString("setProvider:")
        if request.responds(to: selector) {
            _ = request.perform(selector, with: self)
        }
        return request
    }
}
