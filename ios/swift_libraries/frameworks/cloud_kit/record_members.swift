// What Swift adds to records, their names and zones, shares and assets.
//
// Used by Swift games. Uses the Objective-C classes by their selectors, so that nothing hangs on what
// the SDK calls the members it hides from Swift.
//
// Main parts, in order: a record's names and values, going through them, record and zone IDs, shares,
// and exported assets.

import Foundation

@objc protocol RecordMessages {
    var recordType: String { get }
    @objc(objectForKey:) func value(forKey key: String) -> __CKRecordObjCValue?
    @objc(setObject:forKey:) func set(_ value: __CKRecordObjCValue?, forKey key: String)
    func allKeys() -> [String]
    func changedKeys() -> [String]
}

@objc protocol ParticipantMessages {
    var participantID: String? { get }
}

extension CKRecord {
    public typealias RecordType = String
    public typealias FieldKey = String

    public enum SystemType {
        public static let userRecord: CKRecord.RecordType = "Users"
        public static let share: CKRecord.RecordType = "cloudkit.share"
    }

    public enum SystemFieldKey {
        public static var recordID: CKRecord.FieldKey { "___recordID" }
        public static var creatorUserRecordID: CKRecord.FieldKey { "___createdBy" }
        public static var creationDate: CKRecord.FieldKey { "___createTime" }
        public static var lastModifiedUserRecordID: CKRecord.FieldKey { "___modifiedBy" }
        public static var modificationDate: CKRecord.FieldKey { "___modTime" }
        public static let parent: CKRecord.FieldKey = "___parent"
        public static let share: CKRecord.FieldKey = "___share"
    }

    public convenience init(recordType: CKRecord.RecordType, zoneID: CKRecordZone.ID) {
        self.init(__recordType: recordType, recordID: CKRecord.ID(recordName: UUID().uuidString, zoneID: zoneID))
    }

    public convenience init(recordType: CKRecord.RecordType, recordID: CKRecord.ID = CKRecord.ID()) {
        self.init(__recordType: recordType, recordID: recordID)
    }

    public var recordType: CKRecord.RecordType { messages(self, RecordMessages.self).recordType }

    public func object(forKey key: CKRecord.FieldKey) -> __CKRecordObjCValue? {
        messages(self, RecordMessages.self).value(forKey: key)
    }

    public func setObject(_ object: __CKRecordObjCValue?, forKey key: CKRecord.FieldKey) {
        messages(self, RecordMessages.self).set(object, forKey: key)
    }

    public subscript(key: CKRecord.FieldKey) -> __CKRecordObjCValue? {
        get { object(forKey: key) }
        set { setObject(newValue, forKey: key) }
    }

    public func allKeys() -> [CKRecord.FieldKey] { messages(self, RecordMessages.self).allKeys() }

    public func changedKeys() -> [CKRecord.FieldKey] { messages(self, RecordMessages.self).changedKeys() }
}

public struct CKRecordKeyValueIterator: IteratorProtocol {
    public typealias Element = (CKRecord.FieldKey, any CKRecordValueProtocol)

    private let record: CKRecord
    private var keys: IndexingIterator<[String]>

    init(_ record: CKRecord) {
        self.record = record
        keys = record.allKeys().makeIterator()
    }

    public mutating func next() -> (CKRecord.FieldKey, any CKRecordValueProtocol)? {
        while let key = keys.next() {
            let value: AnyObject? = record.object(forKey: key)
            if let value = value as? any CKRecordValueProtocol { return (key, value) }
        }
        return nil
    }
}

extension CKRecord: Sequence {
    public typealias Element = (CKRecord.FieldKey, any CKRecordValueProtocol)
    public typealias Iterator = CKRecordKeyValueIterator

    public func makeIterator() -> CKRecordKeyValueIterator { CKRecordKeyValueIterator(self) }
}

extension CKRecord.ID {
    public convenience init(
        recordName: String = UUID().uuidString, zoneID: CKRecordZone.ID = CKRecordZone.ID.default
    ) {
        self.init(__recordName: recordName, zoneID: zoneID)
    }
}

extension CKRecord.Reference {
    public typealias Action = CKRecord.ReferenceAction
}

public typealias CKRecord_Reference_Action = CKRecord.ReferenceAction

extension CKRecordZone.ID {
    public convenience init(
        zoneName: String = CKRecordZone.ID.defaultZoneName, ownerName: String = CKCurrentUserDefaultName
    ) {
        self.init(__zoneName: zoneName, ownerName: ownerName)
    }

    public static let `default`: CKRecordZone.ID = CKRecordZone.ID(
        zoneName: "_defaultZone", ownerName: CKCurrentUserDefaultName)
    public static let defaultZoneName: String = "_defaultZone"
}

extension CKShare {
    public enum SystemFieldKey {
        public static let title: CKRecord.FieldKey = "cloudkit.title"
        public static let thumbnailImageData: CKRecord.FieldKey = "cloudkit.thumbnailImageData"
        public static let shareType: CKRecord.FieldKey = "cloudkit.type"
    }

    /// Nothing can be shared from this phone, so no one has a link of their own.
    public func oneTimeURL(for participantID: CKShare.Participant.ID) -> URL? { nil }
}

extension CKShare.Participant {
    public typealias ID = String
    public typealias AcceptanceStatus = CKShare.ParticipantAcceptanceStatus
    public typealias Permission = CKShare.ParticipantPermission
    public typealias Role = CKShare.ParticipantRole

    public final var participantID: CKShare.Participant.ID {
        messages(self, ParticipantMessages.self).participantID ?? ""
    }
}

public typealias CKShare_Participant_AcceptanceStatus = CKShare.ParticipantAcceptanceStatus
public typealias CKShare_Participant_Permission = CKShare.ParticipantPermission
public typealias CKShare_Participant_Role = CKShare.ParticipantRole

extension CKAsset {
    public struct ExportedAssetID: Codable, Sendable {
        let path: String
    }

    public convenience init(importing exportedAssetID: CKAsset.ExportedAssetID) {
        self.init(fileURL: URL(fileURLWithPath: exportedAssetID.path))
    }
}
