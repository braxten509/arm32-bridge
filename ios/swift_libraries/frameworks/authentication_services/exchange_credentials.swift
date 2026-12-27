// Every kind of credential an exchange document can hold.
//
// Used by the exchange items of this folder.
// Uses editable fields, passkey extras and the coding helpers of this folder.
//
// Main parts, in order: the kinds and how they are tagged, then each kind's fields.

import Foundation

public enum ASImportableCredential: Codable, Hashable, Sendable {
    case address(ASImportableCredential.Address)
    case apiKey(ASImportableCredential.APIKey)
    case basicAuthentication(ASImportableCredential.BasicAuthentication)
    case creditCard(ASImportableCredential.CreditCard)
    case customFields(ASImportableCredential.CustomFields)
    case driversLicense(ASImportableCredential.DriversLicense)
    case generatedPassword(ASImportableCredential.GeneratedPassword)
    case identityDocument(ASImportableCredential.IdentityDocument)
    case itemReference(ASImportableCredential.ItemReference)
    case note(ASImportableCredential.Note)
    case passkey(ASImportableCredential.Passkey)
    case passport(ASImportableCredential.Passport)
    case personName(ASImportableCredential.PersonName)
    case sshKey(ASImportableCredential.SSHKey)
    case totp(ASImportableCredential.TOTP)
    case wifi(ASImportableCredential.WiFi)

    public struct Address: Codable, Hashable, Sendable {
        public var streetAddress: ASImportableEditableField?
        public var postalCode: ASImportableEditableField?
        public var city: ASImportableEditableField?
        public var territory: ASImportableEditableField?
        public var country: ASImportableEditableField?
        public var telephone: ASImportableEditableField?

        private enum CodingKeys: String, CodingKey {
            case streetAddress, postalCode, city, territory, country
            case telephone = "tel"
        }

        public init(
            streetAddress: ASImportableEditableField?, postalCode: ASImportableEditableField?,
            city: ASImportableEditableField?, territory: ASImportableEditableField?,
            country: ASImportableEditableField?, telephone: ASImportableEditableField?
        ) {
            self.streetAddress = streetAddress
            self.postalCode = postalCode
            self.city = city
            self.territory = territory
            self.country = country
            self.telephone = telephone
        }
    }

    public struct APIKey: Codable, Hashable, Sendable {
        public var key: ASImportableEditableField?
        public var userName: ASImportableEditableField?
        public var keyType: ASImportableEditableField?
        public var url: ASImportableEditableField?
        public var validFrom: ASImportableEditableField?
        public var expiryDate: ASImportableEditableField?

        private enum CodingKeys: String, CodingKey {
            case key, keyType, url, validFrom, expiryDate
            case userName = "username"
        }

        public init(
            key: ASImportableEditableField?, userName: ASImportableEditableField?,
            keyType: ASImportableEditableField?, url: ASImportableEditableField?,
            validFrom: ASImportableEditableField?, expiryDate: ASImportableEditableField?
        ) {
            self.key = key
            self.userName = userName
            self.keyType = keyType
            self.url = url
            self.validFrom = validFrom
            self.expiryDate = expiryDate
        }
    }

    public struct BasicAuthentication: Codable, Hashable, Sendable {
        public var userName: ASImportableEditableField?
        public var password: ASImportableEditableField?

        private enum CodingKeys: String, CodingKey {
            case userName = "username"
            case password
        }

        public init(userName: ASImportableEditableField? = nil, password: ASImportableEditableField? = nil) {
            self.userName = userName
            self.password = password
        }
    }

    public struct CreditCard: Codable, Hashable, Sendable {
        public var number: ASImportableEditableField?
        public var fullName: ASImportableEditableField?
        public var cardType: ASImportableEditableField?
        public var verificationNumber: ASImportableEditableField?
        public var pin: ASImportableEditableField?
        public var expiryDate: ASImportableEditableField?
        public var validFrom: ASImportableEditableField?

        public init(
            number: ASImportableEditableField?, fullName: ASImportableEditableField?,
            cardType: ASImportableEditableField?, verificationNumber: ASImportableEditableField?,
            pin: ASImportableEditableField?, expiryDate: ASImportableEditableField?,
            validFrom: ASImportableEditableField?
        ) {
            self.number = number
            self.fullName = fullName
            self.cardType = cardType
            self.verificationNumber = verificationNumber
            self.pin = pin
            self.expiryDate = expiryDate
            self.validFrom = validFrom
        }
    }

    public struct CustomFields: Codable, Hashable, Sendable {
        public var id: Data?
        public var label: String?
        public var fields: [ASImportableEditableField]

        private enum CodingKeys: String, CodingKey {
            case id, label, fields
        }

        public init(id: Data? = nil, label: String? = nil, fields: [ASImportableEditableField]) {
            self.id = id
            self.label = label
            self.fields = fields
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            id = try container.decodeWebSafeIfPresent(forKey: .id)
            label = try container.decodeIfPresent(String.self, forKey: .label)
            fields = try container.decode([ASImportableEditableField].self, forKey: .fields)
        }

        public func encode(to encoder: any Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encodeWebSafeIfPresent(id, forKey: .id)
            try container.encodeIfPresent(label, forKey: .label)
            try container.encode(fields, forKey: .fields)
        }
    }

    public struct DriversLicense: Codable, Hashable, Sendable {
        public var fullName: ASImportableEditableField?
        public var birthDate: ASImportableEditableField?
        public var issueDate: ASImportableEditableField?
        public var expiryDate: ASImportableEditableField?
        public var issuingAuthority: ASImportableEditableField?
        public var territory: ASImportableEditableField?
        public var country: ASImportableEditableField?
        public var licenseNumber: ASImportableEditableField?
        public var licenseClass: ASImportableEditableField?

        public init(
            fullName: ASImportableEditableField?, birthDate: ASImportableEditableField?,
            issueDate: ASImportableEditableField?, expiryDate: ASImportableEditableField?,
            issuingAuthority: ASImportableEditableField?, territory: ASImportableEditableField?,
            country: ASImportableEditableField?, licenseNumber: ASImportableEditableField?,
            licenseClass: ASImportableEditableField?
        ) {
            self.fullName = fullName
            self.birthDate = birthDate
            self.issueDate = issueDate
            self.expiryDate = expiryDate
            self.issuingAuthority = issuingAuthority
            self.territory = territory
            self.country = country
            self.licenseNumber = licenseNumber
            self.licenseClass = licenseClass
        }
    }

    public struct GeneratedPassword: Codable, Hashable, Sendable {
        public var password: String

        public init(password: String) {
            self.password = password
        }
    }

    public struct IdentityDocument: Codable, Hashable, Sendable {
        public var issuingCountry: ASImportableEditableField?
        public var documentNumber: ASImportableEditableField?
        public var identificationNumber: ASImportableEditableField?
        public var nationality: ASImportableEditableField?
        public var fullName: ASImportableEditableField?
        public var birthDate: ASImportableEditableField?
        public var birthPlace: ASImportableEditableField?
        public var sex: ASImportableEditableField?
        public var issueDate: ASImportableEditableField?
        public var expiryDate: ASImportableEditableField?
        public var issuingAuthority: ASImportableEditableField?

        public init(
            issuingCountry: ASImportableEditableField?, documentNumber: ASImportableEditableField?,
            identificationNumber: ASImportableEditableField?, nationality: ASImportableEditableField?,
            fullName: ASImportableEditableField?, birthDate: ASImportableEditableField?,
            birthPlace: ASImportableEditableField?, sex: ASImportableEditableField?,
            issueDate: ASImportableEditableField?, expiryDate: ASImportableEditableField?,
            issuingAuthority: ASImportableEditableField?
        ) {
            self.issuingCountry = issuingCountry
            self.documentNumber = documentNumber
            self.identificationNumber = identificationNumber
            self.nationality = nationality
            self.fullName = fullName
            self.birthDate = birthDate
            self.birthPlace = birthPlace
            self.sex = sex
            self.issueDate = issueDate
            self.expiryDate = expiryDate
            self.issuingAuthority = issuingAuthority
        }
    }

    public struct Note: Codable, Hashable, Sendable {
        public var content: ASImportableEditableField

        public init(content: ASImportableEditableField) {
            self.content = content
        }
    }

    public struct ItemReference: Codable, Hashable, Sendable {
        public var reference: ASImportableLinkedItem

        public init(reference: ASImportableLinkedItem) {
            self.reference = reference
        }
    }

    public struct Passkey: Codable, Hashable, Sendable {
        public var credentialID: Data
        public var relyingPartyIdentifier: String
        public var userName: String
        public var userDisplayName: String
        public var userHandle: Data
        public var key: Data
        public var fido2Extensions: ASImportableFIDO2Extensions?

        private enum CodingKeys: String, CodingKey {
            case credentialID = "credentialId"
            case relyingPartyIdentifier = "rpId"
            case userName = "username"
            case userDisplayName, userHandle, key, fido2Extensions
        }

        public init(
            credentialID: Data, relyingPartyIdentifier: String, userName: String, userDisplayName: String,
            userHandle: Data, key: Data, fido2Extensions: ASImportableFIDO2Extensions?
        ) {
            self.credentialID = credentialID
            self.relyingPartyIdentifier = relyingPartyIdentifier
            self.userName = userName
            self.userDisplayName = userDisplayName
            self.userHandle = userHandle
            self.key = key
            self.fido2Extensions = fido2Extensions
        }

        public init(
            credentialID: Data, relyingPartyIdentifier: String, userName: String, userDisplayName: String,
            userHandle: Data, key: Data
        ) {
            self.init(
                credentialID: credentialID, relyingPartyIdentifier: relyingPartyIdentifier, userName: userName,
                userDisplayName: userDisplayName, userHandle: userHandle, key: key, fido2Extensions: nil)
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            credentialID = try container.decodeWebSafe(forKey: .credentialID)
            relyingPartyIdentifier = try container.decode(String.self, forKey: .relyingPartyIdentifier)
            userName = try container.decode(String.self, forKey: .userName)
            userDisplayName = try container.decode(String.self, forKey: .userDisplayName)
            userHandle = try container.decodeWebSafe(forKey: .userHandle)
            key = try container.decodeWebSafe(forKey: .key)
            fido2Extensions = try container.decodeIfPresent(
                ASImportableFIDO2Extensions.self, forKey: .fido2Extensions)
        }

        public func encode(to encoder: any Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encodeWebSafe(credentialID, forKey: .credentialID)
            try container.encode(relyingPartyIdentifier, forKey: .relyingPartyIdentifier)
            try container.encode(userName, forKey: .userName)
            try container.encode(userDisplayName, forKey: .userDisplayName)
            try container.encodeWebSafe(userHandle, forKey: .userHandle)
            try container.encodeWebSafe(key, forKey: .key)
            try container.encodeIfPresent(fido2Extensions, forKey: .fido2Extensions)
        }
    }

    public struct Passport: Codable, Hashable, Sendable {
        public var issuingCountry: ASImportableEditableField?
        public var passportType: ASImportableEditableField?
        public var passportNumber: ASImportableEditableField?
        public var nationalIdentificationNumber: ASImportableEditableField?
        public var nationality: ASImportableEditableField?
        public var fullName: ASImportableEditableField?
        public var birthDate: ASImportableEditableField?
        public var birthPlace: ASImportableEditableField?
        public var sex: ASImportableEditableField?
        public var issueDate: ASImportableEditableField?
        public var expiryDate: ASImportableEditableField?
        public var issuingAuthority: ASImportableEditableField?

        public init(
            issuingCountry: ASImportableEditableField?, passportType: ASImportableEditableField?,
            passportNumber: ASImportableEditableField?,
            nationalIdentificationNumber: ASImportableEditableField?, nationality: ASImportableEditableField?,
            fullName: ASImportableEditableField?, birthDate: ASImportableEditableField?,
            birthPlace: ASImportableEditableField?, sex: ASImportableEditableField?,
            issueDate: ASImportableEditableField?, expiryDate: ASImportableEditableField?,
            issuingAuthority: ASImportableEditableField?
        ) {
            self.issuingCountry = issuingCountry
            self.passportType = passportType
            self.passportNumber = passportNumber
            self.nationalIdentificationNumber = nationalIdentificationNumber
            self.nationality = nationality
            self.fullName = fullName
            self.birthDate = birthDate
            self.birthPlace = birthPlace
            self.sex = sex
            self.issueDate = issueDate
            self.expiryDate = expiryDate
            self.issuingAuthority = issuingAuthority
        }
    }

    public struct PersonName: Codable, Hashable, Sendable {
        public var title: ASImportableEditableField?
        public var given: ASImportableEditableField?
        public var givenInformal: ASImportableEditableField?
        public var given2: ASImportableEditableField?
        public var surnamePrefix: ASImportableEditableField?
        public var surname: ASImportableEditableField?
        public var surname2: ASImportableEditableField?
        public var credentials: ASImportableEditableField?
        public var generation: ASImportableEditableField?

        public init(
            title: ASImportableEditableField?, given: ASImportableEditableField?,
            givenInformal: ASImportableEditableField?, given2: ASImportableEditableField?,
            surnamePrefix: ASImportableEditableField?, surname: ASImportableEditableField?,
            surname2: ASImportableEditableField?, credentials: ASImportableEditableField?,
            generation: ASImportableEditableField?
        ) {
            self.title = title
            self.given = given
            self.givenInformal = givenInformal
            self.given2 = given2
            self.surnamePrefix = surnamePrefix
            self.surname = surname
            self.surname2 = surname2
            self.credentials = credentials
            self.generation = generation
        }
    }

    public struct SSHKey: Codable, Hashable, Sendable {
        public var keyType: String
        public var privateKey: Data
        public var keyComment: String?
        public var creationDate: ASImportableEditableField?
        public var expiryDate: ASImportableEditableField?
        public var keyGenerationSource: ASImportableEditableField?

        private enum CodingKeys: String, CodingKey {
            case keyType, privateKey, keyComment, creationDate, expiryDate, keyGenerationSource
        }

        public init(
            keyType: String, privateKey: Data, keyComment: String?, creationDate: ASImportableEditableField?,
            expiryDate: ASImportableEditableField?, keyGenerationSource: ASImportableEditableField?
        ) {
            self.keyType = keyType
            self.privateKey = privateKey
            self.keyComment = keyComment
            self.creationDate = creationDate
            self.expiryDate = expiryDate
            self.keyGenerationSource = keyGenerationSource
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            keyType = try container.decode(String.self, forKey: .keyType)
            privateKey = try container.decodeWebSafe(forKey: .privateKey)
            keyComment = try container.decodeIfPresent(String.self, forKey: .keyComment)
            creationDate = try container.decodeIfPresent(ASImportableEditableField.self, forKey: .creationDate)
            expiryDate = try container.decodeIfPresent(ASImportableEditableField.self, forKey: .expiryDate)
            keyGenerationSource = try container.decodeIfPresent(
                ASImportableEditableField.self, forKey: .keyGenerationSource)
        }

        public func encode(to encoder: any Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encode(keyType, forKey: .keyType)
            try container.encodeWebSafe(privateKey, forKey: .privateKey)
            try container.encodeIfPresent(keyComment, forKey: .keyComment)
            try container.encodeIfPresent(creationDate, forKey: .creationDate)
            try container.encodeIfPresent(expiryDate, forKey: .expiryDate)
            try container.encodeIfPresent(keyGenerationSource, forKey: .keyGenerationSource)
        }
    }

    public struct TOTP: Codable, Hashable, Sendable {
        public enum Algorithm: String, Codable, Hashable, Sendable {
            case sha1
            case sha256
            case sha512
        }

        public var secret: Data
        public var period: UInt16
        public var digits: UInt16
        public var userName: String?
        public var algorithm: ASImportableCredential.TOTP.Algorithm
        public var issuer: String?

        private enum CodingKeys: String, CodingKey {
            case secret, period, digits, algorithm, issuer
            case userName = "username"
        }

        public init(
            secret: Data, period: UInt16, digits: UInt16, userName: String?,
            algorithm: ASImportableCredential.TOTP.Algorithm, issuer: String? = nil
        ) {
            self.secret = secret
            self.period = period
            self.digits = digits
            self.userName = userName
            self.algorithm = algorithm
            self.issuer = issuer
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            let text = try container.decode(String.self, forKey: .secret)
            guard let bytes = Data(base32Text: text) else {
                throw DecodingError.dataCorruptedError(
                    forKey: .secret, in: container, debugDescription: "Not base 32.")
            }
            secret = bytes
            period = try container.decode(UInt16.self, forKey: .period)
            digits = try container.decode(UInt16.self, forKey: .digits)
            userName = try container.decodeIfPresent(String.self, forKey: .userName)
            algorithm = try container.decode(Algorithm.self, forKey: .algorithm)
            issuer = try container.decodeIfPresent(String.self, forKey: .issuer)
        }

        public func encode(to encoder: any Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encode(secret.base32Text, forKey: .secret)
            try container.encode(period, forKey: .period)
            try container.encode(digits, forKey: .digits)
            try container.encodeIfPresent(userName, forKey: .userName)
            try container.encode(algorithm, forKey: .algorithm)
            try container.encodeIfPresent(issuer, forKey: .issuer)
        }
    }

    public struct WiFi: Codable, Hashable, Sendable {
        public var ssid: ASImportableEditableField?
        public var networkSecurityType: ASImportableEditableField?
        public var passphrase: ASImportableEditableField?
        public var hidden: ASImportableEditableField?

        public init(
            ssid: ASImportableEditableField?, networkSecurityType: ASImportableEditableField?,
            passphrase: ASImportableEditableField?, hidden: ASImportableEditableField? = nil
        ) {
            self.ssid = ssid
            self.networkSecurityType = networkSecurityType
            self.passphrase = passphrase
            self.hidden = hidden
        }
    }

    private enum CodingKeys: String, CodingKey {
        case type
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let type = try container.decode(String.self, forKey: .type)
        switch type {
        case "address": self = .address(try Address(from: decoder))
        case "api-key": self = .apiKey(try APIKey(from: decoder))
        case "basic-auth": self = .basicAuthentication(try BasicAuthentication(from: decoder))
        case "credit-card": self = .creditCard(try CreditCard(from: decoder))
        case "custom-fields": self = .customFields(try CustomFields(from: decoder))
        case "drivers-license": self = .driversLicense(try DriversLicense(from: decoder))
        case "generated-password": self = .generatedPassword(try GeneratedPassword(from: decoder))
        case "identity-document": self = .identityDocument(try IdentityDocument(from: decoder))
        case "item-reference": self = .itemReference(try ItemReference(from: decoder))
        case "note": self = .note(try Note(from: decoder))
        case "passkey": self = .passkey(try Passkey(from: decoder))
        case "passport": self = .passport(try Passport(from: decoder))
        case "person-name": self = .personName(try PersonName(from: decoder))
        case "ssh-key": self = .sshKey(try SSHKey(from: decoder))
        case "totp": self = .totp(try TOTP(from: decoder))
        case "wifi": self = .wifi(try WiFi(from: decoder))
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .type, in: container, debugDescription: "Unknown credential type: \(type)")
        }
    }

    public func encode(to encoder: any Encoder) throws {
        let (type, value): (String, any Encodable) =
            switch self {
            case .address(let value): ("address", value)
            case .apiKey(let value): ("api-key", value)
            case .basicAuthentication(let value): ("basic-auth", value)
            case .creditCard(let value): ("credit-card", value)
            case .customFields(let value): ("custom-fields", value)
            case .driversLicense(let value): ("drivers-license", value)
            case .generatedPassword(let value): ("generated-password", value)
            case .identityDocument(let value): ("identity-document", value)
            case .itemReference(let value): ("item-reference", value)
            case .note(let value): ("note", value)
            case .passkey(let value): ("passkey", value)
            case .passport(let value): ("passport", value)
            case .personName(let value): ("person-name", value)
            case .sshKey(let value): ("ssh-key", value)
            case .totp(let value): ("totp", value)
            case .wifi(let value): ("wifi", value)
            }
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(type, forKey: .type)
        try value.encode(to: encoder)
    }
}
