// What the sync engine tells its delegate, as Swift's `CKSyncEngine.Event`.
//
// Used by `sync_engine.swift`'s delegate object. Uses `sync_messages.swift` to read the Objective-C
// events and the database's change types of `database_calls.swift`.
//
// Main parts, in order: the event and its parts, reading one, and how each describes itself.

import Foundation

extension CKSyncEngine {
    public enum Event {
        case stateUpdate(StateUpdate)
        case accountChange(AccountChange)
        case fetchedDatabaseChanges(FetchedDatabaseChanges)
        case fetchedRecordZoneChanges(FetchedRecordZoneChanges)
        case sentDatabaseChanges(SentDatabaseChanges)
        case sentRecordZoneChanges(SentRecordZoneChanges)
        case willFetchChanges(WillFetchChanges)
        case willFetchRecordZoneChanges(WillFetchRecordZoneChanges)
        case didFetchRecordZoneChanges(DidFetchRecordZoneChanges)
        case didFetchChanges(DidFetchChanges)
        case willSendChanges(WillSendChanges)
        case didSendChanges(DidSendChanges)

        public struct StateUpdate {
            public let stateSerialization: State.Serialization
        }

        public struct AccountChange {
            public enum ChangeType {
                case signIn(currentUser: CKRecord.ID)
                case signOut(previousUser: CKRecord.ID)
                case switchAccounts(previousUser: CKRecord.ID, currentUser: CKRecord.ID)
            }
            public let changeType: ChangeType
        }

        public struct FetchedDatabaseChanges {
            public let modifications: [CKDatabase.DatabaseChange.Modification]
            public let deletions: [CKDatabase.DatabaseChange.Deletion]
        }

        public struct FetchedRecordZoneChanges {
            public let modifications: [CKDatabase.RecordZoneChange.Modification]
            public let deletions: [CKDatabase.RecordZoneChange.Deletion]
        }

        public struct SentDatabaseChanges {
            public struct FailedZoneSave {
                public let zone: CKRecordZone
                public let error: CKError
            }
            public let savedZones: [CKRecordZone]
            public let failedZoneSaves: [FailedZoneSave]
            public let deletedZoneIDs: [CKRecordZone.ID]
            public let failedZoneDeletes: [CKRecordZone.ID: CKError]
        }

        public struct SentRecordZoneChanges {
            public struct FailedRecordSave {
                public let record: CKRecord
                public let error: CKError
            }
            public let savedRecords: [CKRecord]
            public let failedRecordSaves: [FailedRecordSave]
            public let deletedRecordIDs: [CKRecord.ID]
            public let failedRecordDeletes: [CKRecord.ID: CKError]
        }

        public struct WillFetchChanges {
            public let context: FetchChangesContext
        }

        public struct WillFetchRecordZoneChanges {
            public let zoneID: CKRecordZone.ID
        }

        public struct DidFetchRecordZoneChanges {
            public let zoneID: CKRecordZone.ID
            public let error: CKError?
        }

        public struct DidFetchChanges {
            public let context: FetchChangesContext
        }

        public struct WillSendChanges {
            public let context: SendChangesContext
        }

        public struct DidSendChanges {
            public let context: SendChangesContext
        }
    }
}

private func failure(_ error: NSError) -> CKError {
    swiftError(error) as! CKError
}

private func deletionReason(_ number: Int) -> CKDatabase.DatabaseChange.Deletion.Reason {
    switch number {
    case 1: return .purged
    case 2: return .encryptedDataReset
    default: return .deleted
    }
}

private func items(_ list: NSArray?) -> [SyncItemMessages] {
    (list ?? []).map { messages($0 as AnyObject, SyncItemMessages.self) }
}

private func failures<ID: Hashable>(_ errors: NSDictionary?) -> [ID: CKError] {
    var found: [ID: CKError] = [:]
    for (key, value) in errors ?? [:] {
        if let id = key as? ID, let error = value as? NSError { found[id] = failure(error) }
    }
    return found
}

extension CKSyncEngine.Event {
    /// The kinds are `CKSyncEngineEventType`, in its order.
    init?(_ event: SyncEventMessages, bridge: EngineBridge) {
        switch event.type {
        case 0:
            guard let saved = event.stateSerialization,
                  let data = messages(saved, SyncSerializationMessages.self).savedState
            else { return nil }
            self = .stateUpdate(.init(stateSerialization: .init(data: data)))
        case 1:
            let change: AccountChange.ChangeType
            switch (event.changeType, event.previousUser, event.currentUser) {
            case (0, _, let current?): change = .signIn(currentUser: current)
            case (1, let previous?, _): change = .signOut(previousUser: previous)
            case (_, let previous?, let current?):
                change = .switchAccounts(previousUser: previous, currentUser: current)
            default: return nil
            }
            self = .accountChange(.init(changeType: change))
        case 2:
            let changed = (event.modifications ?? []).compactMap { $0 as? CKRecordZone }
            let gone = items(event.deletions).compactMap { item in
                item.zoneID.map {
                    CKDatabase.DatabaseChange.Deletion(zoneID: $0, reason: deletionReason(item.reason))
                }
            }
            self = .fetchedDatabaseChanges(
                .init(modifications: changed.map { .init(zoneID: $0.zoneID) }, deletions: gone))
        case 3:
            let changed = (event.modifications ?? []).compactMap { $0 as? CKRecord }
            let gone = items(event.deletions).compactMap { item -> CKDatabase.RecordZoneChange.Deletion? in
                guard let id = item.recordID, let type = item.recordType else { return nil }
                return .init(recordID: id, recordType: type)
            }
            self = .fetchedRecordZoneChanges(
                .init(modifications: changed.map { .init(record: $0) }, deletions: gone))
        case 4:
            let failed = items(event.failedZoneSaves).compactMap { item -> SentDatabaseChanges.FailedZoneSave? in
                guard let zone = item.recordZone, let error = item.error else { return nil }
                return .init(zone: zone, error: failure(error))
            }
            self = .sentDatabaseChanges(.init(
                savedZones: (event.savedZones ?? []).compactMap { $0 as? CKRecordZone },
                failedZoneSaves: failed,
                deletedZoneIDs: (event.deletedZoneIDs ?? []).compactMap { $0 as? CKRecordZone.ID },
                failedZoneDeletes: failures(event.failedZoneDeletes)))
        case 5:
            let failed = items(event.failedRecordSaves).compactMap { item -> SentRecordZoneChanges.FailedRecordSave? in
                guard let record = item.record, let error = item.error else { return nil }
                return .init(record: record, error: failure(error))
            }
            self = .sentRecordZoneChanges(.init(
                savedRecords: (event.savedRecords ?? []).compactMap { $0 as? CKRecord },
                failedRecordSaves: failed,
                deletedRecordIDs: (event.deletedRecordIDs ?? []).compactMap { $0 as? CKRecord.ID },
                failedRecordDeletes: failures(event.failedRecordDeletes)))
        case 6:
            guard let context = event.context else { return nil }
            self = .willFetchChanges(.init(context: bridge.beginningFetch(context)))
        case 7:
            guard let zone = event.zoneID else { return nil }
            self = .willFetchRecordZoneChanges(.init(zoneID: zone))
        case 8:
            guard let zone = event.zoneID else { return nil }
            self = .didFetchRecordZoneChanges(.init(zoneID: zone, error: event.error.map(failure)))
        case 9:
            guard let context = event.context else { return nil }
            self = .didFetchChanges(.init(context: bridge.fetchContext(context)))
        case 10:
            guard let context = event.context else { return nil }
            self = .willSendChanges(.init(context: bridge.sendContext(context)))
        case 11:
            guard let context = event.context else { return nil }
            self = .didSendChanges(.init(context: bridge.sendContext(context)))
        default:
            return nil
        }
    }
}

extension CKSyncEngine.Event.AccountChange.ChangeType: Equatable {}

extension CKSyncEngine.Event: CustomStringConvertible {
    public var description: String {
        switch self {
        case .stateUpdate(let part): return part.description
        case .accountChange(let part): return part.description
        case .fetchedDatabaseChanges(let part): return part.description
        case .fetchedRecordZoneChanges(let part): return part.description
        case .sentDatabaseChanges(let part): return part.description
        case .sentRecordZoneChanges(let part): return part.description
        case .willFetchChanges(let part): return part.description
        case .willFetchRecordZoneChanges(let part): return part.description
        case .didFetchRecordZoneChanges(let part): return part.description
        case .didFetchChanges(let part): return part.description
        case .willSendChanges(let part): return part.description
        case .didSendChanges(let part): return part.description
        }
    }
}

extension CKSyncEngine.Event.StateUpdate: CustomStringConvertible {
    public var description: String { "<StateUpdate>" }
}

extension CKSyncEngine.Event.AccountChange: CustomStringConvertible {
    public var description: String { "<AccountChange \(changeType)>" }
}

extension CKSyncEngine.Event.FetchedDatabaseChanges: CustomStringConvertible {
    public var description: String {
        "<FetchedDatabaseChanges modifications=\(modifications.count) deletions=\(deletions.count)>"
    }
}

extension CKSyncEngine.Event.FetchedRecordZoneChanges: CustomStringConvertible {
    public var description: String {
        "<FetchedRecordZoneChanges modifications=\(modifications.count) deletions=\(deletions.count)>"
    }
}

extension CKSyncEngine.Event.SentDatabaseChanges: CustomStringConvertible {
    public var description: String {
        "<SentDatabaseChanges saved=\(savedZones.count) failed=\(failedZoneSaves.count) "
            + "deleted=\(deletedZoneIDs.count)>"
    }
}

extension CKSyncEngine.Event.SentDatabaseChanges.FailedZoneSave: CustomStringConvertible {
    public var description: String { "<FailedZoneSave \(zone.zoneID) \(error)>" }
}

extension CKSyncEngine.Event.SentRecordZoneChanges: CustomStringConvertible {
    public var description: String {
        "<SentRecordZoneChanges saved=\(savedRecords.count) failed=\(failedRecordSaves.count) "
            + "deleted=\(deletedRecordIDs.count)>"
    }
}

extension CKSyncEngine.Event.SentRecordZoneChanges.FailedRecordSave: CustomStringConvertible {
    public var description: String { "<FailedRecordSave \(record.recordID) \(error)>" }
}

extension CKSyncEngine.Event.WillFetchChanges: CustomStringConvertible {
    public var description: String { "<WillFetchChanges \(context)>" }
}

extension CKSyncEngine.Event.WillFetchRecordZoneChanges: CustomStringConvertible {
    public var description: String { "<WillFetchRecordZoneChanges \(zoneID)>" }
}

extension CKSyncEngine.Event.DidFetchRecordZoneChanges: CustomStringConvertible {
    public var description: String { "<DidFetchRecordZoneChanges \(zoneID)>" }
}

extension CKSyncEngine.Event.DidFetchChanges: CustomStringConvertible {
    public var description: String { "<DidFetchChanges \(context)>" }
}

extension CKSyncEngine.Event.WillSendChanges: CustomStringConvertible {
    public var description: String { "<WillSendChanges \(context)>" }
}

extension CKSyncEngine.Event.DidSendChanges: CustomStringConvertible {
    public var description: String { "<DidSendChanges \(context)>" }
}
