// What changed in a database or a zone since a token, in Swift's own types.
//
// Used by Swift games and by the sync engine's events. Uses the change operations through the blocks of
// `operation_results.swift`.
//
// Main parts, in order: the types of a change, their comparing, the database's changes, a zone's changes.

import Foundation

extension CKDatabase {
    public enum DatabaseChange {
        public struct Modification {
            public let zoneID: CKRecordZone.ID
        }

        public struct Deletion {
            public enum Reason: Sendable {
                case deleted
                case purged
                case encryptedDataReset
            }

            public let zoneID: CKRecordZone.ID
            public let reason: Reason
            public var purged: Bool { reason == .purged }
        }
    }

    public enum RecordZoneChange {
        public struct Modification {
            public let record: CKRecord
        }

        public struct Deletion {
            public let recordID: CKRecord.ID
            public let recordType: CKRecord.RecordType
        }
    }
}

extension CKDatabase.DatabaseChange.Modification: Equatable, Hashable {
    public static func == (
        a: CKDatabase.DatabaseChange.Modification, b: CKDatabase.DatabaseChange.Modification
    ) -> Bool {
        a.zoneID == b.zoneID
    }

    public func hash(into hasher: inout Hasher) { hasher.combine(zoneID) }
}

extension CKDatabase.DatabaseChange.Deletion: Equatable, Hashable {
    public static func == (a: CKDatabase.DatabaseChange.Deletion, b: CKDatabase.DatabaseChange.Deletion) -> Bool {
        a.zoneID == b.zoneID && a.reason == b.reason
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(zoneID)
        hasher.combine(reason)
    }
}

extension CKDatabase.RecordZoneChange.Modification: Equatable, Hashable {
    public static func == (
        a: CKDatabase.RecordZoneChange.Modification, b: CKDatabase.RecordZoneChange.Modification
    ) -> Bool {
        a.record == b.record
    }

    public func hash(into hasher: inout Hasher) { hasher.combine(record) }
}

extension CKDatabase.RecordZoneChange.Deletion: Equatable, Hashable {
    public static func == (a: CKDatabase.RecordZoneChange.Deletion, b: CKDatabase.RecordZoneChange.Deletion) -> Bool {
        a.recordID == b.recordID && a.recordType == b.recordType
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(recordID)
        hasher.combine(recordType)
    }
}

extension CKDatabase {
    @inline(never)
    @preconcurrency public func fetchDatabaseChanges(
        since changeToken: CKServerChangeToken?, resultsLimit: Int? = nil,
        completionHandler: @escaping @Sendable (
            Result<
                (
                    modifications: [CKDatabase.DatabaseChange.Modification],
                    deletions: [CKDatabase.DatabaseChange.Deletion], changeToken: CKServerChangeToken,
                    moreComing: Bool
                ), Error
            >
        ) -> Void
    ) {
        let changed = Gathered<[DatabaseChange.Modification]>([])
        let gone = Gathered<[DatabaseChange.Deletion]>([])
        let operation = CKFetchDatabaseChangesOperation(previousServerChangeToken: changeToken)
        operation.resultsLimit = resultsLimit ?? 0
        let messages = blocks(operation, DatabaseChangesBlocks.self)
        messages.recordZoneWithIDChangedBlock = { id in changed.value.append(.init(zoneID: id)) }
        messages.recordZoneWithIDWasDeletedBlock = { id in gone.value.append(.init(zoneID: id, reason: .deleted)) }
        operation.fetchDatabaseChangesResultBlock = { ending in
            completionHandler(
                ending.map {
                    (
                        modifications: changed.value, deletions: gone.value, changeToken: $0.serverChangeToken,
                        moreComing: $0.moreComing
                    )
                })
        }
        add(operation)
    }

    public func databaseChanges(
        since changeToken: CKServerChangeToken?, resultsLimit: Int? = nil
    ) async throws -> (
        modifications: [CKDatabase.DatabaseChange.Modification], deletions: [CKDatabase.DatabaseChange.Deletion],
        changeToken: CKServerChangeToken, moreComing: Bool
    ) {
        try await waited {
            fetchDatabaseChanges(since: changeToken, resultsLimit: resultsLimit, completionHandler: $0)
        }
    }

    @preconcurrency public func fetchRecordZoneChanges(
        inZoneWith zoneID: CKRecordZone.ID, since changeToken: CKServerChangeToken?,
        desiredKeys: [CKRecord.FieldKey]? = nil, resultsLimit: Int? = nil,
        completionHandler: @escaping @Sendable (
            Result<
                (
                    modificationResultsByID: [CKRecord.ID: Result<CKDatabase.RecordZoneChange.Modification, Error>],
                    deletions: [CKDatabase.RecordZoneChange.Deletion], changeToken: CKServerChangeToken,
                    moreComing: Bool
                ), Error
            >
        ) -> Void
    ) {
        let changed = Gathered<[CKRecord.ID: Result<RecordZoneChange.Modification, Error>]>([:])
        let gone = Gathered<[RecordZoneChange.Deletion]>([])
        let zone = Gathered<Result<(serverChangeToken: CKServerChangeToken, moreComing: Bool), Error>?>(nil)
        let configuration = CKFetchRecordZoneChangesOperation.ZoneConfiguration(
            previousServerChangeToken: changeToken, resultsLimit: resultsLimit, desiredKeys: desiredKeys)
        let operation = CKFetchRecordZoneChangesOperation()
        settings(operation).setRecordZoneIDs([zoneID])
        settings(operation).setConfigurationsByRecordZoneID([zoneID: configuration] as NSDictionary)
        operation.fetchAllChanges = false
        operation.recordWasChangedBlock = { id, result in
            changed.value[id] = result.map { .init(record: $0) }
        }
        operation.recordWithIDWasDeletedBlock = { id, type in
            gone.value.append(.init(recordID: id, recordType: type))
        }
        operation.recordZoneFetchResultBlock = { _, result in
            zone.value = result.map { (serverChangeToken: $0.serverChangeToken, moreComing: $0.moreComing) }
        }
        operation.fetchRecordZoneChangesResultBlock = { ending in
            // The zone's own failure is the call's.
            switch zone.value {
            case .failure(let error): completionHandler(.failure(error))
            case .success(let found):
                completionHandler(
                    .success(
                        (
                            modificationResultsByID: changed.value, deletions: gone.value,
                            changeToken: found.serverChangeToken, moreComing: found.moreComing
                        )))
            case nil:
                if case .failure(let error) = ending {
                    completionHandler(.failure(error))
                } else {
                    completionHandler(.failure(CKError(.internalError)))
                }
            }
        }
        add(operation)
    }

    public func recordZoneChanges(
        inZoneWith zoneID: CKRecordZone.ID, since changeToken: CKServerChangeToken?,
        desiredKeys: [CKRecord.FieldKey]? = nil, resultsLimit: Int? = nil
    ) async throws -> (
        modificationResultsByID: [CKRecord.ID: Result<CKDatabase.RecordZoneChange.Modification, Error>],
        deletions: [CKDatabase.RecordZoneChange.Deletion], changeToken: CKServerChangeToken, moreComing: Bool
    ) {
        try await waited {
            fetchRecordZoneChanges(
                inZoneWith: zoneID, since: changeToken, desiredKeys: desiredKeys, resultsLimit: resultsLimit,
                completionHandler: $0)
        }
    }
}
