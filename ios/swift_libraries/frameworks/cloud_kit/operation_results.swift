// The operations' blocks that tell a `Result`, and the errors' extra facts.
//
// Used by Swift games that run CloudKit operations. Each block is kept here and fed from the
// Objective-C block of the same news, named in `operation_blocks.swift`. Such a block is made from a
// closure written with its type, never one that `map` or another generic function returns: Apple's
// compiler crashes turning such a closure into a block.
//
// Main parts, in order: keeping a block, records, queries, zones, changes, and `CKError`.

import Foundation
import ObjectiveC

private var keys: [String: UnsafeMutableRawPointer] = [:]
private let keysLock = NSLock()

/// One address for each name, which associated objects are kept under.
private func address(_ name: String) -> UnsafeRawPointer {
    keysLock.lock()
    defer { keysLock.unlock() }
    if let known = keys[name] { return UnsafeRawPointer(known) }
    let made = UnsafeMutableRawPointer.allocate(byteCount: 1, alignment: 1)
    keys[name] = made
    return UnsafeRawPointer(made)
}

private final class Kept<Block> {
    let block: Block
    init(_ block: Block) { self.block = block }
}

func keptByObject<Block>(_ object: NSObject, _ name: String) -> Block? {
    (objc_getAssociatedObject(object, address(name)) as? Kept<Block>)?.block
}

func keepByObject<Block>(_ object: NSObject, _ name: String, _ block: Block?) {
    let value = block.map { Kept($0) }
    objc_setAssociatedObject(object, address(name), value, .OBJC_ASSOCIATION_RETAIN)
}

func kept<Block>(_ operation: CKOperation, _ name: String) -> Block? {
    keptByObject(operation, name)
}

func keep<Block>(_ operation: CKOperation, _ name: String, _ block: Block?) {
    keepByObject(operation, name, block)
}

extension CKFetchRecordsOperation {
    public var perRecordResultBlock: ((CKRecord.ID, Result<CKRecord, Error>) -> Void)? {
        get { kept(self, "perRecordResult") }
        @inline(never) set {
            keep(self, "perRecordResult", newValue)
            let target = blocks(self, FetchRecordsBlocks.self)
            if let block = newValue {
                let made: (CKRecord?, CKRecord.ID?, NSError?) -> Void = { record, id, error in
                    if let id { block(id, result(record, error)) }
                }
                target.perRecordCompletionBlock = made
            } else {
                target.perRecordCompletionBlock = nil
            }
        }
    }

    public var fetchRecordsResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "fetchRecordsResult") }
        @inline(never) set {
            keep(self, "fetchRecordsResult", newValue)
            let target = blocks(self, FetchRecordsBlocks.self)
            if let block = newValue {
                let made: (NSDictionary?, NSError?) -> Void = { _, error in
                    block(outcome(error))
                }
                target.fetchRecordsCompletionBlock = made
            } else {
                target.fetchRecordsCompletionBlock = nil
            }
        }
    }
}

extension CKModifyRecordsOperation {
    public var perRecordSaveBlock: ((CKRecord.ID, Result<CKRecord, Error>) -> Void)? {
        get { kept(self, "perRecordSave") }
        @inline(never) set {
            keep(self, "perRecordSave", newValue)
            let target = blocks(self, ModifyRecordsBlocks.self)
            if let block = newValue {
                let made: (CKRecord.ID, CKRecord?, NSError?) -> Void = { id, record, error in
                    block(id, result(record, error))
                }
                target.perRecordSaveBlockOfGameBridge = made
            } else {
                target.perRecordSaveBlockOfGameBridge = nil
            }
        }
    }

    public var perRecordDeleteBlock: ((CKRecord.ID, Result<Void, Error>) -> Void)? {
        get { kept(self, "perRecordDelete") }
        @inline(never) set {
            keep(self, "perRecordDelete", newValue)
            let target = blocks(self, ModifyRecordsBlocks.self)
            if let block = newValue {
                let made: (CKRecord.ID, NSError?) -> Void = { id, error in
                    block(id, outcome(error))
                }
                target.perRecordDeleteBlockOfGameBridge = made
            } else {
                target.perRecordDeleteBlockOfGameBridge = nil
            }
        }
    }

    public var modifyRecordsResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "modifyRecordsResult") }
        @inline(never) set {
            keep(self, "modifyRecordsResult", newValue)
            let target = blocks(self, ModifyRecordsBlocks.self)
            if let block = newValue {
                let made: (NSArray?, NSArray?, NSError?) -> Void = { _, _, error in
                    block(outcome(error))
                }
                target.modifyRecordsCompletionBlock = made
            } else {
                target.modifyRecordsCompletionBlock = nil
            }
        }
    }
}

extension CKQueryOperation {
    public var recordMatchedBlock: ((CKRecord.ID, Result<CKRecord, Error>) -> Void)? {
        get { kept(self, "recordMatched") }
        @inline(never) set {
            keep(self, "recordMatched", newValue)
            let target = blocks(self, QueryBlocks.self)
            if let block = newValue {
                let made: (CKRecord.ID, CKRecord?, NSError?) -> Void = { id, record, error in
                    block(id, result(record, error))
                }
                target.recordMatchedBlockOfGameBridge = made
            } else {
                target.recordMatchedBlockOfGameBridge = nil
            }
        }
    }

    public var queryResultBlock: ((Result<CKQueryOperation.Cursor?, Error>) -> Void)? {
        get { kept(self, "queryResult") }
        @inline(never) set {
            keep(self, "queryResult", newValue)
            let target = blocks(self, QueryBlocks.self)
            if let block = newValue {
                let made: (CKQueryOperation.Cursor?, NSError?) -> Void = { cursor, error in
                    if let error { return block(.failure(swiftError(error))) }
                    block(.success(cursor))
                }
                target.queryCompletionBlock = made
            } else {
                target.queryCompletionBlock = nil
            }
        }
    }
}

extension CKFetchRecordZonesOperation {
    public var perRecordZoneResultBlock: ((CKRecordZone.ID, Result<CKRecordZone, Error>) -> Void)? {
        get { kept(self, "perZoneResult") }
        @inline(never) set {
            keep(self, "perZoneResult", newValue)
            let target = blocks(self, FetchZonesBlocks.self)
            if let block = newValue {
                let made: (CKRecordZone?, CKRecordZone.ID?, NSError?) -> Void = { zone, id, error in
                    if let id { block(id, result(zone, error)) }
                }
                target.perRecordZoneCompletionBlock = made
            } else {
                target.perRecordZoneCompletionBlock = nil
            }
        }
    }

    public var fetchRecordZonesResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "fetchZonesResult") }
        @inline(never) set {
            keep(self, "fetchZonesResult", newValue)
            let target = blocks(self, FetchZonesBlocks.self)
            if let block = newValue {
                let made: (NSDictionary?, NSError?) -> Void = { _, error in
                    block(outcome(error))
                }
                target.fetchRecordZonesCompletionBlock = made
            } else {
                target.fetchRecordZonesCompletionBlock = nil
            }
        }
    }
}

extension CKModifyRecordZonesOperation {
    public var perRecordZoneSaveBlock: ((CKRecordZone.ID, Result<CKRecordZone, Error>) -> Void)? {
        get { kept(self, "perZoneSave") }
        @inline(never) set {
            keep(self, "perZoneSave", newValue)
            let target = blocks(self, ModifyZonesBlocks.self)
            if let block = newValue {
                let made: (CKRecordZone.ID, CKRecordZone?, NSError?) -> Void = { id, zone, error in
                    block(id, result(zone, error))
                }
                target.perRecordZoneSaveBlockOfGameBridge = made
            } else {
                target.perRecordZoneSaveBlockOfGameBridge = nil
            }
        }
    }

    public var perRecordZoneDeleteBlock: ((CKRecordZone.ID, Result<Void, Error>) -> Void)? {
        get { kept(self, "perZoneDelete") }
        @inline(never) set {
            keep(self, "perZoneDelete", newValue)
            let target = blocks(self, ModifyZonesBlocks.self)
            if let block = newValue {
                let made: (CKRecordZone.ID, NSError?) -> Void = { id, error in
                    block(id, outcome(error))
                }
                target.perRecordZoneDeleteBlockOfGameBridge = made
            } else {
                target.perRecordZoneDeleteBlockOfGameBridge = nil
            }
        }
    }

    public var modifyRecordZonesResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "modifyZonesResult") }
        @inline(never) set {
            keep(self, "modifyZonesResult", newValue)
            let target = blocks(self, ModifyZonesBlocks.self)
            if let block = newValue {
                let made: (NSArray?, NSArray?, NSError?) -> Void = { _, _, error in
                    block(outcome(error))
                }
                target.modifyRecordZonesCompletionBlock = made
            } else {
                target.modifyRecordZonesCompletionBlock = nil
            }
        }
    }
}

extension CKFetchDatabaseChangesOperation {
    public var fetchDatabaseChangesResultBlock: (
        (Result<(serverChangeToken: CKServerChangeToken, moreComing: Bool), Error>) -> Void
    )? {
        get { kept(self, "databaseChangesResult") }
        @inline(never) set {
            keep(self, "databaseChangesResult", newValue)
            let target = blocks(self, DatabaseChangesBlocks.self)
            if let block = newValue {
                let made: (CKServerChangeToken?, Bool, NSError?) -> Void = { token, more, error in
                    if let error { return block(.failure(swiftError(error))) }
                    if let token { block(.success((token, more))) }
                }
                target.fetchDatabaseChangesCompletionBlock = made
            } else {
                target.fetchDatabaseChangesCompletionBlock = nil
            }
        }
    }
}

extension CKFetchRecordZoneChangesOperation {
    public var recordWasChangedBlock: ((CKRecord.ID, Result<CKRecord, Error>) -> Void)? {
        get { kept(self, "recordWasChanged") }
        @inline(never) set {
            keep(self, "recordWasChanged", newValue)
            let target = blocks(self, ZoneChangesBlocks.self)
            if let block = newValue {
                let made: (CKRecord.ID, CKRecord?, NSError?) -> Void = { id, record, error in
                    block(id, result(record, error))
                }
                target.recordWasChangedBlockOfGameBridge = made
            } else {
                target.recordWasChangedBlockOfGameBridge = nil
            }
        }
    }

    public var recordZoneFetchResultBlock: (
        (CKRecordZone.ID,
         Result<(serverChangeToken: CKServerChangeToken, clientChangeTokenData: Data?, moreComing: Bool), Error>)
            -> Void
    )? {
        get { kept(self, "zoneFetchResult") }
        @inline(never) set {
            keep(self, "zoneFetchResult", newValue)
            let target = blocks(self, ZoneChangesBlocks.self)
            if let block = newValue {
                let made: (CKRecordZone.ID, CKServerChangeToken?, NSData?, Bool, NSError?) -> Void = {
                    zone, token, clientData, more, error in
                    if let error { return block(zone, .failure(swiftError(error))) }
                    if let token { block(zone, .success((token, clientData as Data?, more))) }
                }
                target.recordZoneFetchCompletionBlock = made
            } else {
                target.recordZoneFetchCompletionBlock = nil
            }
        }
    }

    public var fetchRecordZoneChangesResultBlock: ((Result<Void, Error>) -> Void)? {
        get { kept(self, "zoneChangesResult") }
        @inline(never) set {
            keep(self, "zoneChangesResult", newValue)
            let target = blocks(self, ZoneChangesBlocks.self)
            if let block = newValue {
                let made: (NSError?) -> Void = { error in
                    block(outcome(error))
                }
                target.fetchRecordZoneChangesCompletionBlock = made
            } else {
                target.fetchRecordZoneChangesCompletionBlock = nil
            }
        }
    }
}

extension CKError {
    public var retryAfterSeconds: Double? { userInfo[CKErrorRetryAfterKey] as? Double }
    public var serverRecord: CKRecord? { userInfo[CKRecordChangedErrorServerRecordKey] as? CKRecord }
    public var clientRecord: CKRecord? { userInfo[CKRecordChangedErrorClientRecordKey] as? CKRecord }
    public var ancestorRecord: CKRecord? { userInfo[CKRecordChangedErrorAncestorRecordKey] as? CKRecord }
    public var partialErrorsByItemID: [AnyHashable: Error]? {
        userInfo[CKPartialErrorsByItemIDKey] as? [AnyHashable: Error]
    }
}
