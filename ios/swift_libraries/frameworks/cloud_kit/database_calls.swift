// The database's calls that answer for each item: records, queries, zones and subscriptions.
//
// Used by Swift games. Uses CloudKit's operations through the blocks of `operation_results.swift` and
// `sharing_results.swift`.
//
// Main parts, in order: collecting answers, records, queries, zones and subscriptions.

import Foundation

/// Gathers an operation's answers, which come on its own thread, one at a time.
final class Gathered<Value>: @unchecked Sendable {
    var value: Value
    init(_ value: Value) { self.value = value }
}

/// The answer of a whole request: one that failed only item by item still has what each came to.
func whole<Value>(_ ending: Result<Void, Error>, _ value: () -> Value) -> Result<Value, Error> {
    if case .failure(let error) = ending {
        let problem = error as NSError
        if problem.domain != CKErrorDomain || problem.code != CKError.Code.partialFailure.rawValue {
            return .failure(error)
        }
    }
    return .success(value())
}

/// Waits for a call that answers to a completion handler.
func waited<Value>(_ start: (@escaping @Sendable (Result<Value, Error>) -> Void) -> Void) async throws -> Value {
    try await withCheckedThrowingContinuation { continuation in
        start { continuation.resume(with: $0) }
    }
}

extension CKDatabase {
    typealias MatchResults = [(CKRecord.ID, Result<CKRecord, Error>)]

    @preconcurrency public func fetch(
        withRecordIDs recordIDs: [CKRecord.ID], desiredKeys: [CKRecord.FieldKey]? = nil,
        completionHandler: @escaping @Sendable (Result<[CKRecord.ID: Result<CKRecord, Error>], Error>) -> Void
    ) {
        let found = Gathered<[CKRecord.ID: Result<CKRecord, Error>]>([:])
        let operation = CKFetchRecordsOperation(recordIDs: recordIDs)
        operation.desiredKeys = desiredKeys
        operation.perRecordResultBlock = { id, result in found.value[id] = result }
        operation.fetchRecordsResultBlock = { ending in completionHandler(whole(ending) { found.value }) }
        add(operation)
    }

    public func records(
        for ids: [CKRecord.ID], desiredKeys: [CKRecord.FieldKey]? = nil
    ) async throws -> [CKRecord.ID: Result<CKRecord, Error>] {
        try await waited { fetch(withRecordIDs: ids, desiredKeys: desiredKeys, completionHandler: $0) }
    }

    @preconcurrency public func modifyRecords(
        saving recordsToSave: [CKRecord], deleting recordIDsToDelete: [CKRecord.ID],
        savePolicy: CKModifyRecordsOperation.RecordSavePolicy = .ifServerRecordUnchanged, atomically: Bool = true,
        completionHandler: @escaping @Sendable (
            Result<
                (
                    saveResults: [CKRecord.ID: Result<CKRecord, Error>],
                    deleteResults: [CKRecord.ID: Result<Void, Error>]
                ),
                Error
            >
        ) -> Void
    ) {
        let saved = Gathered<[CKRecord.ID: Result<CKRecord, Error>]>([:])
        let deleted = Gathered<[CKRecord.ID: Result<Void, Error>]>([:])
        let operation = CKModifyRecordsOperation()
        settings(operation).setRecordsToSave(recordsToSave)
        settings(operation).setRecordIDsToDelete(recordIDsToDelete)
        operation.savePolicy = savePolicy
        operation.isAtomic = atomically
        operation.perRecordSaveBlock = { id, result in saved.value[id] = result }
        operation.perRecordDeleteBlock = { id, result in deleted.value[id] = result }
        operation.modifyRecordsResultBlock = { ending in
            completionHandler(whole(ending) { (saveResults: saved.value, deleteResults: deleted.value) })
        }
        add(operation)
    }

    public func modifyRecords(
        saving recordsToSave: [CKRecord], deleting recordIDsToDelete: [CKRecord.ID],
        savePolicy: CKModifyRecordsOperation.RecordSavePolicy = .ifServerRecordUnchanged, atomically: Bool = true
    ) async throws -> (
        saveResults: [CKRecord.ID: Result<CKRecord, Error>], deleteResults: [CKRecord.ID: Result<Void, Error>]
    ) {
        try await waited {
            modifyRecords(
                saving: recordsToSave, deleting: recordIDsToDelete, savePolicy: savePolicy, atomically: atomically,
                completionHandler: $0)
        }
    }

    // MARK: Queries

    @preconcurrency public func fetch(
        withQuery query: CKQuery, inZoneWith zoneID: CKRecordZone.ID? = nil,
        desiredKeys: [CKRecord.FieldKey]? = nil, resultsLimit: Int = CKQueryOperation.maximumResults,
        completionHandler: @escaping @Sendable (
            Result<
                (matchResults: [(CKRecord.ID, Result<CKRecord, Error>)], queryCursor: CKQueryOperation.Cursor?),
                Error
            >
        ) -> Void
    ) {
        let operation = CKQueryOperation(query: query)
        operation.zoneID = zoneID
        page(operation, desiredKeys, resultsLimit, completionHandler)
    }

    @preconcurrency public func fetch(
        withCursor queryCursor: CKQueryOperation.Cursor, desiredKeys: [CKRecord.FieldKey]? = nil,
        resultsLimit: Int = CKQueryOperation.maximumResults,
        completionHandler: @escaping @Sendable (
            Result<
                (matchResults: [(CKRecord.ID, Result<CKRecord, Error>)], queryCursor: CKQueryOperation.Cursor?),
                Error
            >
        ) -> Void
    ) {
        page(CKQueryOperation(cursor: queryCursor), desiredKeys, resultsLimit, completionHandler)
    }

    public func records(
        matching query: CKQuery, inZoneWith zoneID: CKRecordZone.ID? = nil,
        desiredKeys: [CKRecord.FieldKey]? = nil, resultsLimit: Int = CKQueryOperation.maximumResults
    ) async throws -> (matchResults: [(CKRecord.ID, Result<CKRecord, Error>)], queryCursor: CKQueryOperation.Cursor?) {
        try await waited {
            fetch(
                withQuery: query, inZoneWith: zoneID, desiredKeys: desiredKeys, resultsLimit: resultsLimit,
                completionHandler: $0)
        }
    }

    public func records(
        continuingMatchFrom queryCursor: CKQueryOperation.Cursor,
        desiredKeys: [CKRecord.FieldKey]? = nil, resultsLimit: Int = CKQueryOperation.maximumResults
    ) async throws -> (matchResults: [(CKRecord.ID, Result<CKRecord, Error>)], queryCursor: CKQueryOperation.Cursor?) {
        try await waited {
            fetch(
                withCursor: queryCursor, desiredKeys: desiredKeys, resultsLimit: resultsLimit, completionHandler: $0)
        }
    }

    private func page(
        _ operation: CKQueryOperation, _ desiredKeys: [CKRecord.FieldKey]?, _ resultsLimit: Int,
        _ completionHandler: @escaping @Sendable (
            Result<(matchResults: MatchResults, queryCursor: CKQueryOperation.Cursor?), Error>
        ) -> Void
    ) {
        let found = Gathered<MatchResults>([])
        operation.desiredKeys = desiredKeys
        operation.resultsLimit = resultsLimit
        operation.recordMatchedBlock = { id, result in found.value.append((id, result)) }
        operation.queryResultBlock = { ending in
            completionHandler(ending.map { (matchResults: found.value, queryCursor: $0) })
        }
        add(operation)
    }

    // MARK: Zones

    @preconcurrency public func fetch(
        withRecordZoneIDs zoneIDs: [CKRecordZone.ID],
        completionHandler: @escaping @Sendable (
            Result<[CKRecordZone.ID: Result<CKRecordZone, Error>], Error>
        ) -> Void
    ) {
        let found = Gathered<[CKRecordZone.ID: Result<CKRecordZone, Error>]>([:])
        let operation = CKFetchRecordZonesOperation(recordZoneIDs: zoneIDs)
        operation.perRecordZoneResultBlock = { id, result in found.value[id] = result }
        operation.fetchRecordZonesResultBlock = { ending in completionHandler(whole(ending) { found.value }) }
        add(operation)
    }

    public func recordZones(
        for ids: [CKRecordZone.ID]
    ) async throws -> [CKRecordZone.ID: Result<CKRecordZone, Error>] {
        try await waited { fetch(withRecordZoneIDs: ids, completionHandler: $0) }
    }

    @preconcurrency public func modifyRecordZones(
        saving recordZonesToSave: [CKRecordZone], deleting recordZoneIDsToDelete: [CKRecordZone.ID],
        completionHandler: @escaping @Sendable (
            Result<
                (
                    saveResults: [CKRecordZone.ID: Result<CKRecordZone, Error>],
                    deleteResults: [CKRecordZone.ID: Result<Void, Error>]
                ), Error
            >
        ) -> Void
    ) {
        let saved = Gathered<[CKRecordZone.ID: Result<CKRecordZone, Error>]>([:])
        let deleted = Gathered<[CKRecordZone.ID: Result<Void, Error>]>([:])
        let operation = CKModifyRecordZonesOperation()
        settings(operation).setRecordZonesToSave(recordZonesToSave)
        settings(operation).setRecordZoneIDsToDelete(recordZoneIDsToDelete)
        operation.perRecordZoneSaveBlock = { id, result in saved.value[id] = result }
        operation.perRecordZoneDeleteBlock = { id, result in deleted.value[id] = result }
        operation.modifyRecordZonesResultBlock = { ending in
            completionHandler(whole(ending) { (saveResults: saved.value, deleteResults: deleted.value) })
        }
        add(operation)
    }

    public func modifyRecordZones(
        saving recordZonesToSave: [CKRecordZone], deleting recordZoneIDsToDelete: [CKRecordZone.ID]
    ) async throws -> (
        saveResults: [CKRecordZone.ID: Result<CKRecordZone, Error>],
        deleteResults: [CKRecordZone.ID: Result<Void, Error>]
    ) {
        try await waited {
            modifyRecordZones(
                saving: recordZonesToSave, deleting: recordZoneIDsToDelete, completionHandler: $0)
        }
    }

    // MARK: Subscriptions

    @preconcurrency public func fetch(
        withSubscriptionIDs subscriptionIDs: [CKSubscription.ID],
        completionHandler: @escaping @Sendable (
            Result<[CKSubscription.ID: Result<CKSubscription, Error>], Error>
        ) -> Void
    ) {
        let found = Gathered<[CKSubscription.ID: Result<CKSubscription, Error>]>([:])
        let operation = CKFetchSubscriptionsOperation(subscriptionIDs: subscriptionIDs)
        operation.perSubscriptionResultBlock = { id, result in found.value[id] = result }
        operation.fetchSubscriptionsResultBlock = { ending in completionHandler(whole(ending) { found.value }) }
        add(operation)
    }

    public func subscriptions(
        for ids: [CKSubscription.ID]
    ) async throws -> [CKSubscription.ID: Result<CKSubscription, Error>] {
        try await waited { fetch(withSubscriptionIDs: ids, completionHandler: $0) }
    }

    @preconcurrency public func modifySubscriptions(
        saving subscriptionsToSave: [CKSubscription], deleting subscriptionIDsToDelete: [CKSubscription.ID],
        completionHandler: @escaping @Sendable (
            Result<
                (
                    saveResults: [CKSubscription.ID: Result<CKSubscription, Error>],
                    deleteResults: [CKSubscription.ID: Result<Void, Error>]
                ), Error
            >
        ) -> Void
    ) {
        let saved = Gathered<[CKSubscription.ID: Result<CKSubscription, Error>]>([:])
        let deleted = Gathered<[CKSubscription.ID: Result<Void, Error>]>([:])
        let operation = CKModifySubscriptionsOperation()
        settings(operation).setSubscriptionsToSave(subscriptionsToSave)
        operation.subscriptionIDsToDelete = subscriptionIDsToDelete
        operation.perSubscriptionSaveBlock = { id, result in saved.value[id] = result }
        operation.perSubscriptionDeleteBlock = { id, result in deleted.value[id] = result }
        operation.modifySubscriptionsResultBlock = { ending in
            completionHandler(whole(ending) { (saveResults: saved.value, deleteResults: deleted.value) })
        }
        add(operation)
    }

    public func modifySubscriptions(
        saving subscriptionsToSave: [CKSubscription], deleting subscriptionIDsToDelete: [CKSubscription.ID]
    ) async throws -> (
        saveResults: [CKSubscription.ID: Result<CKSubscription, Error>],
        deleteResults: [CKSubscription.ID: Result<Void, Error>]
    ) {
        try await waited {
            modifySubscriptions(
                saving: subscriptionsToSave, deleting: subscriptionIDsToDelete, completionHandler: $0)
        }
    }
}
