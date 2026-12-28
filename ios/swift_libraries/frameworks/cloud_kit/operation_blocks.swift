// The blocks of CloudKit's operations by their Objective-C names, and the errors they give.
//
// Used by the result blocks and the calls of this layer. The names are our own protocols, so
// that they don't hang on what the SDK calls the older blocks.
//
// Main parts, in order: the protocols of each operation, the cast to them, and errors for Swift.

import Foundation

@objc protocol FetchRecordsBlocks {
    var perRecordCompletionBlock: ((CKRecord?, CKRecord.ID?, NSError?) -> Void)? { get set }
    var fetchRecordsCompletionBlock: ((NSDictionary?, NSError?) -> Void)? { get set }
}

@objc protocol ModifyRecordsBlocks {
    var perRecordSaveBlockOfGameBridge: ((CKRecord.ID, CKRecord?, NSError?) -> Void)? {
        @objc(perRecordSaveBlock) get
        @objc(setPerRecordSaveBlock:) set
    }
    var perRecordDeleteBlockOfGameBridge: ((CKRecord.ID, NSError?) -> Void)? {
        @objc(perRecordDeleteBlock) get
        @objc(setPerRecordDeleteBlock:) set
    }
    var modifyRecordsCompletionBlock: ((NSArray?, NSArray?, NSError?) -> Void)? { get set }
}

@objc protocol QueryBlocks {
    var recordMatchedBlockOfGameBridge: ((CKRecord.ID, CKRecord?, NSError?) -> Void)? {
        @objc(recordMatchedBlock) get
        @objc(setRecordMatchedBlock:) set
    }
    var queryCompletionBlock: ((CKQueryOperation.Cursor?, NSError?) -> Void)? { get set }
}

@objc protocol FetchZonesBlocks {
    var perRecordZoneCompletionBlock: ((CKRecordZone?, CKRecordZone.ID?, NSError?) -> Void)? {
        get set
    }
    var fetchRecordZonesCompletionBlock: ((NSDictionary?, NSError?) -> Void)? { get set }
}

@objc protocol ModifyZonesBlocks {
    var perRecordZoneSaveBlockOfGameBridge: ((CKRecordZone.ID, CKRecordZone?, NSError?) -> Void)? {
        @objc(perRecordZoneSaveBlock) get
        @objc(setPerRecordZoneSaveBlock:) set
    }
    var perRecordZoneDeleteBlockOfGameBridge: ((CKRecordZone.ID, NSError?) -> Void)? {
        @objc(perRecordZoneDeleteBlock) get
        @objc(setPerRecordZoneDeleteBlock:) set
    }
    var modifyRecordZonesCompletionBlock: ((NSArray?, NSArray?, NSError?) -> Void)? { get set }
}

@objc protocol FetchSubscriptionsBlocks {
    var perSubscriptionCompletionBlock: ((CKSubscription?, NSString?, NSError?) -> Void)? {
        get set
    }
    var fetchSubscriptionCompletionBlock: ((NSDictionary?, NSError?) -> Void)? { get set }
}

@objc protocol ModifySubscriptionsBlocks {
    var perSubscriptionSaveBlockOfGameBridge: ((NSString, CKSubscription?, NSError?) -> Void)? {
        @objc(perSubscriptionSaveBlock) get
        @objc(setPerSubscriptionSaveBlock:) set
    }
    var perSubscriptionDeleteBlockOfGameBridge: ((NSString, NSError?) -> Void)? {
        @objc(perSubscriptionDeleteBlock) get
        @objc(setPerSubscriptionDeleteBlock:) set
    }
    var modifySubscriptionsCompletionBlock: ((NSArray?, NSArray?, NSError?) -> Void)? {
        get set
    }
}

@objc protocol DatabaseChangesBlocks {
    var recordZoneWithIDChangedBlock: ((CKRecordZone.ID) -> Void)? { get set }
    var recordZoneWithIDWasDeletedBlock: ((CKRecordZone.ID) -> Void)? { get set }
    var fetchDatabaseChangesCompletionBlock: (
        (CKServerChangeToken?, Bool, NSError?) -> Void
    )? { get set }
}

@objc protocol ZoneChangesBlocks {
    var recordWasChangedBlockOfGameBridge: ((CKRecord.ID, CKRecord?, NSError?) -> Void)? {
        @objc(recordWasChangedBlock) get
        @objc(setRecordWasChangedBlock:) set
    }
    var recordWithIDWasDeletedBlockOfGameBridge: ((CKRecord.ID, NSString) -> Void)? {
        @objc(recordWithIDWasDeletedBlock) get
        @objc(setRecordWithIDWasDeletedBlock:) set
    }
    var recordZoneFetchCompletionBlock: (
        (CKRecordZone.ID, CKServerChangeToken?, NSData?, Bool, NSError?) -> Void
    )? { get set }
    var fetchRecordZoneChangesCompletionBlock: ((NSError?) -> Void)? { get set }
}

@objc protocol ShareBlocks {
    var perShareMetadataBlock: ((NSURL, CKShare.Metadata?, NSError?) -> Void)? { get set }
    var fetchShareMetadataCompletionBlock: ((NSError?) -> Void)? { get set }
    var perShareCompletionBlock: ((CKShare.Metadata, CKShare?, NSError?) -> Void)? { get set }
    var acceptSharesCompletionBlock: ((NSError?) -> Void)? { get set }
    var perShareParticipantCompletionBlock: (
        (CKUserIdentity.LookupInfo, CKShare.Participant?, NSError?) -> Void
    )? { get set }
    var fetchShareParticipantsCompletionBlock: ((NSError?) -> Void)? { get set }
    var perShareAccessRequestCompletionBlock: ((NSURL, NSError?) -> Void)? { get set }
    var shareAccessRequestCompletionBlock: ((NSError?) -> Void)? { get set }
}

@objc protocol OtherBlocks {
    var discoverAllUserIdentitiesCompletionBlock: ((NSError?) -> Void)? { get set }
    var discoverUserIdentitiesCompletionBlock: ((NSError?) -> Void)? { get set }
    var fetchWebAuthTokenCompletionBlock: ((NSString?, NSError?) -> Void)? { get set }
}

/// An operation is its own messages; this only tells Swift their names.
func blocks<Messages>(_ operation: CKOperation, _: Messages.Type) -> Messages {
    unsafeBitCast(operation, to: Messages.self)
}

/// An `NSError` of CloudKit's domain is a `CKError` to Swift.
func swiftError(_ error: NSError) -> Error {
    error as Error
}

func result<Value>(_ value: Value?, _ error: NSError?) -> Result<Value, Error> {
    if let error { return .failure(swiftError(error)) }
    if let value { return .success(value) }
    return .failure(CKError(.internalError))
}

func outcome(_ error: NSError?) -> Result<Void, Error> {
    if let error { return .failure(swiftError(error)) }
    return .success(())
}
