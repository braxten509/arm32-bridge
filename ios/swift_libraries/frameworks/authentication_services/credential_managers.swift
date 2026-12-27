// Saving passwords, reporting passkey changes, and moving credentials between password apps.
//
// Used by games that keep the system's password list up to date, and by password apps.
// Uses the exchange data of this folder. The phone has no password manager to hand anything to.
//
// Main parts, in order: website scopes, reports, saving, and export and import.

import Foundation

public let ASCredentialExchangeActivity: String = "ASCredentialExchangeActivity"
public let ASCredentialImportToken: String = "ASCredentialImportToken"

private func noPasswordManager() -> NSError {
    NSError(
        domain: "com.apple.AuthenticationServices.AuthorizationError", code: 1004,
        userInfo: [NSLocalizedDescriptionKey: "This phone has no password manager."])
}

public struct ASAutoFillURLScope: Codable, Hashable, Sendable {
    public enum Scheme: String, Codable, Sendable {
        case http
        case https
    }

    public var scheme: ASAutoFillURLScope.Scheme
    public var host: String
    public var port: Int?
    public var path: String

    private enum CodingKeys: String, CodingKey {
        case scheme
        case host
        case port
        case path
    }

    public init(scheme: ASAutoFillURLScope.Scheme = .https, host: String, port: Int? = nil, path: String = "") {
        self.scheme = scheme
        self.host = host
        self.port = port
        self.path = path
    }

    public init?(url: URL) {
        guard let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let scheme = parts.scheme.flatMap({ Scheme(rawValue: $0.lowercased()) }),
              let host = parts.host, !host.isEmpty
        else { return nil }
        self.init(scheme: scheme, host: host, port: parts.port, path: parts.path)
    }

    public var url: URL? {
        var parts = URLComponents()
        parts.scheme = scheme.rawValue
        parts.host = host
        parts.port = port
        parts.path = path.isEmpty || path.hasPrefix("/") ? path : "/" + path
        return parts.url
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(scheme, forKey: .scheme)
        try container.encode(host, forKey: .host)
        try container.encodeIfPresent(port, forKey: .port)
        try container.encode(path, forKey: .path)
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        scheme = try container.decode(Scheme.self, forKey: .scheme)
        host = try container.decode(String.self, forKey: .host)
        port = try container.decodeIfPresent(Int.self, forKey: .port)
        path = try container.decode(String.self, forKey: .path)
    }
}

// A report only informs a password manager; with none, there is nothing to change and nothing fails.
public final class ASCredentialUpdater {
    public init() {}

    public func reportPublicKeyCredentialUpdate(
        relyingPartyIdentifier: String, userHandle: Data, newName: String
    ) async throws {}

    public func reportUnknownPublicKeyCredential(relyingPartyIdentifier: String, credentialID: Data) async throws {}

    public func reportAllAcceptedPublicKeyCredentials(
        relyingPartyIdentifier: String, userHandle: Data, acceptedCredentialIDs: [Data]
    ) async throws {}

    public func reportUnusedPasswordCredential(domain: String, userName: String) async throws {}
}

public final class ASCredentialDataManager {
    public init() {}
}

extension ASCredentialDataManager {
    public func save(
        password: ASPasswordCredential, for scope: ASAutoFillURLScope, title: String? = nil,
        anchor: ASPresentationAnchor
    ) async throws {
        throw noPasswordManager()
    }
}

extension ASCredentialDataManager {
    public func reportPublicKeyCredentialUpdate(
        relyingPartyIdentifier: String, userHandle: Data, newName: String
    ) async throws {}

    public func reportUnknownPublicKeyCredential(relyingPartyIdentifier: String, credentialID: Data) async throws {}

    public func reportAllAcceptedPublicKeyCredentials(
        relyingPartyIdentifier: String, userHandle: Data, acceptedCredentialIDs: [Data]
    ) async throws {}

    public func reportUnusedPasswordCredential(domain: String, userName: String) async throws {}
}

public class ASCredentialExportManager {
    public struct ExportOptions: Codable, Equatable, Hashable {
        public let formatVersion: ASExportedCredentialData.FormatVersion
    }

    private let anchor: ASPresentationAnchor

    private init(anchor: ASPresentationAnchor) {
        self.anchor = anchor
    }

    public convenience init(presentationAnchor: ASPresentationAnchor) {
        self.init(anchor: presentationAnchor)
    }

    public func requestExport(
        for extensionBundleIdentifier: String? = nil
    ) async throws -> ASCredentialExportManager.ExportOptions {
        throw noPasswordManager()
    }

    public func exportCredentials(_ credentialData: ASExportedCredentialData) async throws {
        throw noPasswordManager()
    }
}

public class ASCredentialImportManager {
    public init() {}

    public func importCredentials(token: UUID) async throws -> ASExportedCredentialData {
        throw noPasswordManager()
    }
}
