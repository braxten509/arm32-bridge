// Reads the contact fields associated with a Contacts error.
//
// Used by apps that show why a contact could not be read or saved.
// Uses the error's Objective-C user info dictionary.
//
// Main parts, in order: affected records, record identifiers, and key paths.

@_exported import Contacts
import Foundation

extension CNError {
    public var affectedRecords: [AnyObject]? {
        userInfo[CNErrorUserInfoAffectedRecordsKey] as? [AnyObject]
    }

    public var affectedRecordIdentifiers: [String]? {
        userInfo[CNErrorUserInfoAffectedRecordIdentifiersKey] as? [String]
    }

    public var keyPaths: [String]? {
        userInfo[CNErrorUserInfoKeyPathsKey] as? [String]
    }
}
