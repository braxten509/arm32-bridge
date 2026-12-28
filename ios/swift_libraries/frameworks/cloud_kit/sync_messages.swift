// The messages the Swift sync engine sends to Game Bridge's Objective-C one.
//
// Used by `sync_engine.swift` and `sync_events.swift`. The classes are reached by name, so that this
// layer does not hang on what the SDK calls them.
//
// Main parts, in order: the engine and its parts, the events, and making objects.

import Foundation

@objc protocol SyncConfigurationMessages {
    func setDatabase(_ database: AnyObject?)
    func setDelegate(_ delegate: AnyObject?)
    func setStateSerialization(_ serialization: AnyObject?)
    func setAutomaticallySync(_ automatically: Bool)
    func setSubscriptionID(_ id: String?)
}

@objc protocol SyncSerializationMessages {
    var savedState: Data? { get }
    func setSavedState(_ data: Data?)
}

@objc protocol SyncEngineMessages {
    var state: AnyObject { get }
    @objc(fetchChangesWithCompletionHandler:)
    func fetchChanges(completionHandler: @escaping (NSError?) -> Void)
    @objc(sendChangesWithCompletionHandler:)
    func sendChanges(completionHandler: @escaping (NSError?) -> Void)
    @objc(cancelOperationsWithCompletionHandler:)
    func cancelOperations(completionHandler: @escaping (NSError?) -> Void)
}

@objc protocol SyncStateMessages {
    var pendingRecordZoneChanges: NSArray { get }
    var pendingDatabaseChanges: NSArray { get }
    var hasPendingUntrackedChanges: Bool { @objc(hasPendingUntrackedChanges) get }
    var zoneIDsWithUnfetchedServerChanges: NSArray { get }
    func setHasPendingUntrackedChanges(_ pending: Bool)
    func addPendingRecordZoneChanges(_ changes: [AnyObject])
    func removePendingRecordZoneChanges(_ changes: [AnyObject])
    func addPendingDatabaseChanges(_ changes: [AnyObject])
    func removePendingDatabaseChanges(_ changes: [AnyObject])
}

@objc protocol SyncChangeMessages {
    var type: Int { get }
    var recordID: CKRecord.ID? { get }
    var zoneID: CKRecordZone.ID? { get }
    var zone: CKRecordZone? { get }
    func setType(_ type: Int)
    func setRecordID(_ id: CKRecord.ID)
    func setZoneID(_ id: CKRecordZone.ID)
}

@objc protocol SyncBatchMessages {
    func setRecordsToSave(_ records: [CKRecord])
    func setRecordIDsToDelete(_ ids: [CKRecord.ID])
    func setAtomicByZone(_ atomic: Bool)
}

@objc protocol SyncContextMessages {
    var reason: Int { get }
}

/// Each event answers the ones of these its own kind has.
@objc protocol SyncEventMessages {
    var type: Int { get }
    var stateSerialization: AnyObject? { get }
    var changeType: Int { get }
    var previousUser: CKRecord.ID? { get }
    var currentUser: CKRecord.ID? { get }
    var modifications: NSArray? { get }
    var deletions: NSArray? { get }
    var savedZones: NSArray? { get }
    var failedZoneSaves: NSArray? { get }
    var deletedZoneIDs: NSArray? { get }
    var failedZoneDeletes: NSDictionary? { get }
    var savedRecords: NSArray? { get }
    var failedRecordSaves: NSArray? { get }
    var deletedRecordIDs: NSArray? { get }
    var failedRecordDeletes: NSDictionary? { get }
    var context: AnyObject? { get }
    var zoneID: CKRecordZone.ID? { get }
    var error: NSError? { get }
}

/// The parts of the events' lists: deletions and failed saves.
@objc protocol SyncItemMessages {
    var zoneID: CKRecordZone.ID? { get }
    var recordID: CKRecord.ID? { get }
    var recordType: String? { get }
    var reason: Int { get }
    var recordZone: CKRecordZone? { get }
    var record: CKRecord? { get }
    var error: NSError? { get }
}

/// An object is its own messages; this only tells Swift their names.
func messages<Messages>(_ object: AnyObject, _: Messages.Type) -> Messages {
    unsafeBitCast(object, to: Messages.self)
}

func objectClass(_ name: String) -> NSObject.Type {
    NSClassFromString(name) as! NSObject.Type
}

func madeObject(_ name: String) -> AnyObject {
    objectClass(name).init()
}
