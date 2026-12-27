// The credential exchange document: its header, accounts, collections, items and fields.
//
// Used by password apps that move credentials.
// Uses the credential kinds, extensions and coding helpers of this folder.
//
// Main parts, in order: the document, accounts, collections, links, items, scopes, and fields.

import Foundation

public struct ASExportedCredentialData: Codable, Hashable, Sendable {
    public enum FormatVersion: String, CaseIterable, Codable, Equatable, Hashable, Sendable {
        case v1

        private enum CodingKeys: String, CodingKey {
            case major
            case minor
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            guard try container.decode(Int.self, forKey: .major) == 1 else {
                throw DecodingError.dataCorruptedError(
                    forKey: .major, in: container, debugDescription: "Unknown format version.")
            }
            self = .v1
        }

        public func encode(to encoder: any Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encode(1, forKey: .major)
            try container.encode(0, forKey: .minor)
        }
    }

    public let formatVersion: ASExportedCredentialData.FormatVersion
    public let exporterRelyingPartyIdentifier: String
    public let exporterDisplayName: String
    public let timestamp: Date
    public var accounts: [ASImportableAccount]

    private enum CodingKeys: String, CodingKey {
        case formatVersion = "version"
        case exporterRelyingPartyIdentifier = "exporterRpId"
        case exporterDisplayName
        case timestamp
        case accounts
    }

    public init(
        accounts: [ASImportableAccount], formatVersion: ASExportedCredentialData.FormatVersion,
        exporterRelyingPartyIdentifier: String, exporterDisplayName: String, timestamp: Date
    ) {
        self.accounts = accounts
        self.formatVersion = formatVersion
        self.exporterRelyingPartyIdentifier = exporterRelyingPartyIdentifier
        self.exporterDisplayName = exporterDisplayName
        self.timestamp = timestamp
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(formatVersion, forKey: .formatVersion)
        try container.encode(exporterRelyingPartyIdentifier, forKey: .exporterRelyingPartyIdentifier)
        try container.encode(exporterDisplayName, forKey: .exporterDisplayName)
        try container.encodeSeconds(timestamp, forKey: .timestamp)
        try container.encode(accounts, forKey: .accounts)
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        formatVersion = try container.decode(FormatVersion.self, forKey: .formatVersion)
        exporterRelyingPartyIdentifier = try container.decode(String.self, forKey: .exporterRelyingPartyIdentifier)
        exporterDisplayName = try container.decode(String.self, forKey: .exporterDisplayName)
        timestamp = try container.decodeSeconds(forKey: .timestamp)
        accounts = try container.decode([ASImportableAccount].self, forKey: .accounts)
    }
}

public struct ASImportableAccount: Codable, Hashable, Sendable {
    public var id: Data
    public var userName: String
    public var email: String
    public var fullName: String?
    public var collections: [ASImportableCollection]
    public var items: [ASImportableItem]

    private enum CodingKeys: String, CodingKey {
        case id
        case userName = "username"
        case email
        case fullName
        case collections
        case items
    }

    public init(
        id: Data, userName: String, email: String, fullName: String? = nil, collections: [ASImportableCollection],
        items: [ASImportableItem]
    ) {
        self.id = id
        self.userName = userName
        self.email = email
        self.fullName = fullName
        self.collections = collections
        self.items = items
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decodeWebSafe(forKey: .id)
        userName = try container.decode(String.self, forKey: .userName)
        email = try container.decode(String.self, forKey: .email)
        fullName = try container.decodeIfPresent(String.self, forKey: .fullName)
        collections = try container.decode([ASImportableCollection].self, forKey: .collections)
        items = try container.decode([ASImportableItem].self, forKey: .items)
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encodeWebSafe(id, forKey: .id)
        try container.encode(userName, forKey: .userName)
        try container.encode(email, forKey: .email)
        try container.encodeIfPresent(fullName, forKey: .fullName)
        try container.encode(collections, forKey: .collections)
        try container.encode(items, forKey: .items)
    }
}

public struct ASImportableCollection: Codable, Hashable, Sendable {
    public var id: Data
    public var created: Date?
    public var lastModified: Date?
    public var title: String
    public var subtitle: String?
    public var items: [ASImportableLinkedItem]
    public var subcollections: [ASImportableCollection]

    private enum CodingKeys: String, CodingKey {
        case id
        case created = "creationAt"
        case lastModified = "modifiedAt"
        case title
        case subtitle
        case items
        case subcollections = "subCollections"
    }

    public init(
        id: Data, created: Date?, lastModified: Date?, title: String, subtitle: String? = nil,
        items: [ASImportableLinkedItem], subcollections: [ASImportableCollection] = []
    ) {
        self.id = id
        self.created = created
        self.lastModified = lastModified
        self.title = title
        self.subtitle = subtitle
        self.items = items
        self.subcollections = subcollections
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decodeWebSafe(forKey: .id)
        created = try container.decodeSecondsIfPresent(forKey: .created)
        lastModified = try container.decodeSecondsIfPresent(forKey: .lastModified)
        title = try container.decode(String.self, forKey: .title)
        subtitle = try container.decodeIfPresent(String.self, forKey: .subtitle)
        items = try container.decode([ASImportableLinkedItem].self, forKey: .items)
        subcollections = try container.decodeIfPresent(
            [ASImportableCollection].self, forKey: .subcollections) ?? []
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encodeWebSafe(id, forKey: .id)
        try container.encodeSecondsIfPresent(created, forKey: .created)
        try container.encodeSecondsIfPresent(lastModified, forKey: .lastModified)
        try container.encode(title, forKey: .title)
        try container.encodeIfPresent(subtitle, forKey: .subtitle)
        try container.encode(items, forKey: .items)
        try container.encode(subcollections, forKey: .subcollections)
    }
}

public struct ASImportableLinkedItem: Codable, Hashable, Sendable {
    public var item: Data
    public var account: Data?

    private enum CodingKeys: String, CodingKey {
        case item
        case account
    }

    public init(item: Data, account: Data? = nil) {
        self.item = item
        self.account = account
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        item = try container.decodeWebSafe(forKey: .item)
        account = try container.decodeWebSafeIfPresent(forKey: .account)
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encodeWebSafe(item, forKey: .item)
        try container.encodeWebSafeIfPresent(account, forKey: .account)
    }
}

public struct ASImportableItem: Codable, Hashable, Sendable {
    public var id: Data
    public var created: Date?
    public var lastModified: Date?
    public var title: String
    public var subtitle: String?
    public var favorite: Bool
    public var scope: ASImportableCredentialScope?
    public var tags: [String]
    public var credentials: [ASImportableCredential]
    public var extensions: [ASImportableExtension]

    private enum CodingKeys: String, CodingKey {
        case id
        case created = "creationAt"
        case lastModified = "modifiedAt"
        case title
        case subtitle
        case favorite
        case scope
        case credentials
        case tags
        case extensions
    }

    public init(
        id: Data, created: Date? = nil, lastModified: Date? = nil, title: String, subtitle: String? = nil,
        favorite: Bool = false, scope: ASImportableCredentialScope? = nil, credentials: [ASImportableCredential],
        tags: [String] = [], extensions: [ASImportableExtension] = []
    ) {
        self.id = id
        self.created = created
        self.lastModified = lastModified
        self.title = title
        self.subtitle = subtitle
        self.favorite = favorite
        self.scope = scope
        self.credentials = credentials
        self.tags = tags
        self.extensions = extensions
    }

    public init(
        id: Data, title: String, subtitle: String? = nil, favorite: Bool = false,
        scope: ASImportableCredentialScope? = nil, credentials: [ASImportableCredential], tags: [String] = []
    ) {
        self.init(
            id: id, created: nil, lastModified: nil, title: title, subtitle: subtitle, favorite: favorite,
            scope: scope, credentials: credentials, tags: tags, extensions: [])
    }

    public init(
        id: Data, created: Date, lastModified: Date, title: String, subtitle: String? = nil, favorite: Bool = false,
        scope: ASImportableCredentialScope? = nil, credentials: [ASImportableCredential], tags: [String] = []
    ) {
        self.init(
            id: id, created: Optional(created), lastModified: Optional(lastModified), title: title,
            subtitle: subtitle, favorite: favorite, scope: scope, credentials: credentials, tags: tags,
            extensions: [])
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decodeWebSafe(forKey: .id)
        created = try container.decodeSecondsIfPresent(forKey: .created)
        lastModified = try container.decodeSecondsIfPresent(forKey: .lastModified)
        title = try container.decode(String.self, forKey: .title)
        subtitle = try container.decodeIfPresent(String.self, forKey: .subtitle)
        favorite = try container.decodeIfPresent(Bool.self, forKey: .favorite) ?? false
        scope = try container.decodeIfPresent(ASImportableCredentialScope.self, forKey: .scope)
        credentials = try container.decode([ASImportableCredential].self, forKey: .credentials)
        tags = try container.decodeIfPresent([String].self, forKey: .tags) ?? []
        extensions = try container.decodeIfPresent([ASImportableExtension].self, forKey: .extensions) ?? []
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encodeWebSafe(id, forKey: .id)
        try container.encodeSecondsIfPresent(created, forKey: .created)
        try container.encodeSecondsIfPresent(lastModified, forKey: .lastModified)
        try container.encode(title, forKey: .title)
        try container.encodeIfPresent(subtitle, forKey: .subtitle)
        try container.encode(favorite, forKey: .favorite)
        try container.encodeIfPresent(scope, forKey: .scope)
        try container.encode(credentials, forKey: .credentials)
        try container.encode(tags, forKey: .tags)
        try container.encode(extensions, forKey: .extensions)
    }
}

public struct ASImportableCredentialScope: Codable, Hashable, Sendable {
    public var urls: [URL]
    public var androidApps: [ASImportableCredentialScope.AndroidAppID]

    public init(urls: [URL], androidApps: [ASImportableCredentialScope.AndroidAppID] = []) {
        self.urls = urls
        self.androidApps = androidApps
    }
}

extension ASImportableCredentialScope {
    public struct AndroidAppID: Codable, Hashable, Sendable {
        public var bundleID: String
        public var certificate: ASImportableCredentialScope.AndroidAppCertificationFingerprint?
        public var name: String?

        private enum CodingKeys: String, CodingKey {
            case bundleID = "bundleId"
            case certificate
            case name
        }

        public init(
            bundleID: String, certificate: ASImportableCredentialScope.AndroidAppCertificationFingerprint?,
            name: String?
        ) {
            self.bundleID = bundleID
            self.certificate = certificate
            self.name = name
        }
    }

    public struct AndroidAppCertificationFingerprint: Codable, Hashable, Sendable {
        public var fingerprint: Data
        public var hashAlgorithm: String

        private enum CodingKeys: String, CodingKey {
            case fingerprint
            case hashAlgorithm = "hashAlg"
        }

        public init(fingerprint: Data, hashAlgorithm: String) {
            self.fingerprint = fingerprint
            self.hashAlgorithm = hashAlgorithm
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            fingerprint = try container.decodeWebSafe(forKey: .fingerprint)
            hashAlgorithm = try container.decode(String.self, forKey: .hashAlgorithm)
        }

        public func encode(to encoder: any Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encodeWebSafe(fingerprint, forKey: .fingerprint)
            try container.encode(hashAlgorithm, forKey: .hashAlgorithm)
        }
    }
}

public struct ASImportableEditableField: Codable, Hashable, Sendable {
    public enum FieldType: String, Codable, Hashable, Sendable {
        case string
        case concealedString = "concealed-string"
        case email
        case number
        case boolean
        case date
        case yearMonth = "year-month"
        case wifiNetworkSecurityType = "wifi-network-security-type"
        case countryCode = "country-code"
        case subdivisionCode = "subdivision-code"
    }

    public var id: Data?
    public var fieldType: ASImportableEditableField.FieldType
    public var value: String
    public var label: String?

    private enum CodingKeys: String, CodingKey {
        case id
        case fieldType
        case value
        case label
    }

    public init(id: Data?, fieldType: ASImportableEditableField.FieldType, value: String, label: String? = nil) {
        self.id = id
        self.fieldType = fieldType
        self.value = value
        self.label = label
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decodeWebSafeIfPresent(forKey: .id)
        fieldType = try container.decode(FieldType.self, forKey: .fieldType)
        value = try container.decode(String.self, forKey: .value)
        label = try container.decodeIfPresent(String.self, forKey: .label)
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encodeWebSafeIfPresent(id, forKey: .id)
        try container.encode(fieldType, forKey: .fieldType)
        try container.encode(value, forKey: .value)
        try container.encodeIfPresent(label, forKey: .label)
    }
}
