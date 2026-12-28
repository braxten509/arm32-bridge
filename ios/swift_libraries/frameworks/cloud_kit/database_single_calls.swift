// The database's calls about one thing or all things: the `async` forms Swift declares itself.
//
// Used by Swift games. Uses the database's Objective-C methods by their selectors.
//
// Main parts, in order: the messages, waiting for an answer, records and queries, zones, subscriptions,
// and `configuredWith`.

import Foundation

@objc protocol DatabaseMessages {
    @objc(fetchRecordWithID:completionHandler:)
    func fetchRecord(_ id: CKRecord.ID, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(saveRecord:completionHandler:)
    func saveRecord(_ record: CKRecord, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(deleteRecordWithID:completionHandler:)
    func deleteRecord(_ id: CKRecord.ID, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(performQuery:inZoneWithID:completionHandler:)
    func perform(
        _ query: CKQuery, zone: CKRecordZone.ID?, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(fetchAllRecordZonesWithCompletionHandler:)
    func fetchAllZones(done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(fetchRecordZoneWithID:completionHandler:)
    func fetchZone(_ id: CKRecordZone.ID, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(saveRecordZone:completionHandler:)
    func saveZone(_ zone: CKRecordZone, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(deleteRecordZoneWithID:completionHandler:)
    func deleteZone(_ id: CKRecordZone.ID, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(fetchAllSubscriptionsWithCompletionHandler:)
    func fetchAllSubscriptions(done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(fetchSubscriptionWithID:completionHandler:)
    func fetchSubscription(_ id: String, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(saveSubscription:completionHandler:)
    func saveSubscription(
        _ subscription: CKSubscription, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(deleteSubscriptionWithID:completionHandler:)
    func deleteSubscription(_ id: String, done: @escaping (AnyObject?, NSError?) -> Void)
}

/// Makes a call that answers to a completion handler. Never inlined, and nothing else makes its
/// block: Apple's compiler crashes on a block made inside an `async` function.
@inline(never)
private func ask(
    _ start: (@escaping (AnyObject?, NSError?) -> Void) -> Void,
    _ continuation: CheckedContinuation<Gathered<AnyObject?>, Error>
) {
    start { value, error in
        if let error {
            continuation.resume(throwing: swiftError(error))
        } else {
            continuation.resume(returning: Gathered(value))
        }
    }
}

/// A call's object or its error; nothing for neither.
func answered(
    _ start: (@escaping (AnyObject?, NSError?) -> Void) -> Void
) async throws -> AnyObject? {
    let answer: Gathered<AnyObject?> = try await withCheckedThrowingContinuation { ask(start, $0) }
    return answer.value
}

/// The same, where an answer is owed.
func owed<Value>(
    _ start: (@escaping (AnyObject?, NSError?) -> Void) -> Void
) async throws -> Value {
    guard let value = try await answered(start) as? Value else { throw CKError(.internalError) }
    return value
}

extension CKDatabase {
    private var messagesOfDatabase: DatabaseMessages { messages(self, DatabaseMessages.self) }

    @usableFromInline
    internal func _record(for recordID: CKRecord.ID) async throws -> CKRecord {
        try await owed { messagesOfDatabase.fetchRecord(recordID, done: $0) }
    }

    @usableFromInline
    internal func _save(_ record: CKRecord) async throws -> CKRecord {
        try await owed { messagesOfDatabase.saveRecord(record, done: $0) }
    }

    @usableFromInline
    internal func _deleteRecord(withID recordID: CKRecord.ID) async throws -> CKRecord.ID {
        try await owed { messagesOfDatabase.deleteRecord(recordID, done: $0) }
    }

    @_disfavoredOverload public func records(
        matching query: CKQuery, inZoneWith zoneID: CKRecordZone.ID?
    ) async throws -> [CKRecord] {
        try await owed { messagesOfDatabase.perform(query, zone: zoneID, done: $0) }
    }

    @usableFromInline
    internal func _allRecordZones() async throws -> [CKRecordZone] {
        try await owed { messagesOfDatabase.fetchAllZones(done: $0) }
    }

    @usableFromInline
    internal func _recordZone(for zoneID: CKRecordZone.ID) async throws -> CKRecordZone {
        try await owed { messagesOfDatabase.fetchZone(zoneID, done: $0) }
    }

    @usableFromInline
    internal func _save(_ zone: CKRecordZone) async throws -> CKRecordZone {
        try await owed { messagesOfDatabase.saveZone(zone, done: $0) }
    }

    @usableFromInline
    internal func _deleteRecordZone(withID zoneID: CKRecordZone.ID) async throws -> CKRecordZone.ID {
        try await owed { messagesOfDatabase.deleteZone(zoneID, done: $0) }
    }

    @usableFromInline
    internal func _allSubscriptions() async throws -> [CKSubscription] {
        try await owed { messagesOfDatabase.fetchAllSubscriptions(done: $0) }
    }

    @preconcurrency public func fetch(
        withSubscriptionID subscriptionID: CKSubscription.ID,
        completionHandler: @escaping @Sendable (CKSubscription?, Error?) -> Void
    ) {
        messagesOfDatabase.fetchSubscription(subscriptionID) { value, error in
            completionHandler(value as? CKSubscription, error.map(swiftError))
        }
    }

    public func subscription(for subscriptionID: CKSubscription.ID) async throws -> CKSubscription {
        try await owed { messagesOfDatabase.fetchSubscription(subscriptionID, done: $0) }
    }

    @usableFromInline
    internal func _save(_ subscription: CKSubscription) async throws -> CKSubscription {
        try await owed { messagesOfDatabase.saveSubscription(subscription, done: $0) }
    }

    @preconcurrency public func delete(
        withSubscriptionID subscriptionID: CKSubscription.ID,
        completionHandler: @escaping @Sendable (String?, Error?) -> Void
    ) {
        messagesOfDatabase.deleteSubscription(subscriptionID) { value, error in
            completionHandler(value as? String, error.map(swiftError))
        }
    }

    @discardableResult
    public func deleteSubscription(withID subscriptionID: CKSubscription.ID) async throws -> CKSubscription.ID {
        try await owed { messagesOfDatabase.deleteSubscription(subscriptionID, done: $0) }
    }

    @discardableResult
    public func configuredWith<R>(
        configuration: CKOperation.Configuration? = nil, group: CKOperationGroup? = nil,
        body: (_ configuredDatabase: CKDatabase) throws -> R
    ) rethrows -> R {
        // Nothing here goes over a network, so there is nothing to set up.
        try body(self)
    }

    @discardableResult
    @preconcurrency public func configuredWith<R>(
        configuration: CKOperation.Configuration? = nil, group: CKOperationGroup? = nil,
        body: @Sendable (_ configuredDatabase: CKDatabase) async throws -> R
    ) async rethrows -> R {
        try await body(self)
    }
}
