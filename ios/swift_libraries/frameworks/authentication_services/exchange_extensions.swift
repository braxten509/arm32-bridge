// The exchange format's passkey extras and sharing details.
//
// Used by the exchange documents and passkey credentials of this folder.
// Uses the coding helpers of this folder.
//
// Main parts, in order: passkey secrets and blobs, then an item's sharing list.

import Foundation

public struct ASImportableFIDO2Extensions: Codable, Hashable, Sendable {
    public var hmacCredentials: ASImportableFIDO2HMACCredential?
    public var largeBlob: ASImportableFIDO2LargeBlob?

    public init(
        hmacCredentials: ASImportableFIDO2HMACCredential? = nil, largeBlob: ASImportableFIDO2LargeBlob? = nil
    ) {
        self.hmacCredentials = hmacCredentials
        self.largeBlob = largeBlob
    }
}

public struct ASImportableFIDO2HMACCredential: Codable, Hashable, Sendable {
    public enum Algorithm: String, Codable, Sendable {
        case sha256
    }

    public var algorithm: ASImportableFIDO2HMACCredential.Algorithm
    public var credentialWithUV: Data
    public var credentialWithoutUV: Data

    private enum CodingKeys: String, CodingKey {
        case algorithm
        case credentialWithUV = "credWithUV"
        case credentialWithoutUV = "credWithoutUV"
    }

    public init(
        algorithm: ASImportableFIDO2HMACCredential.Algorithm, credentialWithUV: Data, credentialWithoutUV: Data
    ) {
        self.algorithm = algorithm
        self.credentialWithUV = credentialWithUV
        self.credentialWithoutUV = credentialWithoutUV
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        algorithm = try container.decode(Algorithm.self, forKey: .algorithm)
        credentialWithUV = try container.decodeWebSafe(forKey: .credentialWithUV)
        credentialWithoutUV = try container.decodeWebSafe(forKey: .credentialWithoutUV)
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(algorithm, forKey: .algorithm)
        try container.encodeWebSafe(credentialWithUV, forKey: .credentialWithUV)
        try container.encodeWebSafe(credentialWithoutUV, forKey: .credentialWithoutUV)
    }
}

public struct ASImportableFIDO2LargeBlob: Codable, Hashable, Sendable {
    public var uncompressedSize: Int
    public var data: Data

    private enum CodingKeys: String, CodingKey {
        case uncompressedSize
        case data
    }

    public init(uncompressedSize: Int, data: Data) {
        self.uncompressedSize = uncompressedSize
        self.data = data
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        uncompressedSize = try container.decode(Int.self, forKey: .uncompressedSize)
        data = try container.decodeWebSafe(forKey: .data)
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(uncompressedSize, forKey: .uncompressedSize)
        try container.encodeWebSafe(data, forKey: .data)
    }
}

public enum ASImportableExtension: Codable, Hashable, Sendable {
    case shared(ASImportableExtension.Shared)

    private enum CodingKeys: String, CodingKey {
        case name
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let name = try container.decode(String.self, forKey: .name)
        guard name == "shared" else {
            throw DecodingError.dataCorruptedError(
                forKey: .name, in: container, debugDescription: "Unknown extension: \(name)")
        }
        self = .shared(try Shared(from: decoder))
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .shared(let shared):
            try container.encode("shared", forKey: .name)
            try shared.encode(to: encoder)
        }
    }

    public struct Shared: Codable, Hashable, Sendable {
        public struct SharingAccessor: Codable, Hashable, Sendable {
            public enum AccessorType: String, Codable, Sendable {
                case user
                case group
            }

            public enum Permission: String, Codable, Sendable {
                case read
                case readSecret
                case update
                case create
                case delete
                case share
                case manage
            }

            public var type: ASImportableExtension.Shared.SharingAccessor.AccessorType
            public var accountID: Data
            public var name: String
            public var permissions: [ASImportableExtension.Shared.SharingAccessor.Permission]

            private enum CodingKeys: String, CodingKey {
                case type
                case accountID = "accountId"
                case name
                case permissions
            }

            public init(
                type: ASImportableExtension.Shared.SharingAccessor.AccessorType, accountID: Data, name: String,
                permissions: [ASImportableExtension.Shared.SharingAccessor.Permission]
            ) {
                self.type = type
                self.accountID = accountID
                self.name = name
                self.permissions = permissions
            }

            public init(from decoder: any Decoder) throws {
                let container = try decoder.container(keyedBy: CodingKeys.self)
                type = try container.decode(AccessorType.self, forKey: .type)
                accountID = try container.decodeWebSafe(forKey: .accountID)
                name = try container.decode(String.self, forKey: .name)
                permissions = try container.decode([Permission].self, forKey: .permissions)
            }

            public func encode(to encoder: any Encoder) throws {
                var container = encoder.container(keyedBy: CodingKeys.self)
                try container.encode(type, forKey: .type)
                try container.encodeWebSafe(accountID, forKey: .accountID)
                try container.encode(name, forKey: .name)
                try container.encode(permissions, forKey: .permissions)
            }
        }

        public var accessors: [ASImportableExtension.Shared.SharingAccessor]

        public init(accessors: [ASImportableExtension.Shared.SharingAccessor]) {
            self.accessors = accessors
        }
    }
}
