// A contact's identity for SwiftUI lists, and how it describes itself in logs.
//
// Used by apps that list or print contacts.
// Uses the contact's Objective-C identifier and name fields.
//
// Main parts, in order: the identity, then the three descriptions.

import Foundation

extension CNContact: Identifiable {
    public typealias ID = UUID

    @objc open dynamic var id: UUID {
        // A system identifier begins with a UUID and may name its kind after a colon.
        let leading = identifier.split(separator: ":").first.map(String.init) ?? identifier
        if let parsed = UUID(uuidString: leading) {
            return parsed
        }
        var bytes = [UInt8](repeating: 0, count: 16)
        for (index, byte) in identifier.utf8.enumerated() {
            bytes[index % 16] = bytes[index % 16] &* 31 &+ byte
        }
        return bytes.withUnsafeBytes { UUID(uuid: $0.load(as: uuid_t.self)) }
    }
}

extension CNContact {
    private var fetchedNameParts: [String] {
        var parts: [String] = []
        if isKeyAvailable(CNContactGivenNameKey) {
            parts.append("givenName=\(givenName)")
        }
        if isKeyAvailable(CNContactFamilyNameKey) {
            parts.append("familyName=\(familyName)")
        }
        if isKeyAvailable(CNContactOrganizationNameKey) {
            parts.append("organizationName=\(organizationName)")
        }
        return parts
    }

    @objc public override dynamic var description: String {
        let address = Unmanaged.passUnretained(self).toOpaque()
        let fields = ["identifier=\(identifier)"] + fetchedNameParts
        return "<\(type(of: self)): \(address): \(fields.joined(separator: ", "))>"
    }

    // Log lines that may leave the phone must not carry the person's name.
    @objc public dynamic var shortDebugDescription: String {
        "<\(type(of: self)): identifier=\(identifier)>"
    }

    @objc public override dynamic var debugDescription: String {
        description
    }
}
