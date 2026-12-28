// What Swift adds to the operations themselves: their initializers and the values it types anew.
//
// Used by Swift games and by this layer's calls. The operations are filled by their Objective-C
// selectors after a plain `init`.
//
// Main parts, in order: the messages, identifiers and keys, record and zone initializers, then
// subscriptions.

import Foundation

@objc protocol OperationMessages {
    var operationID: String? { get }
}

@objc protocol KeysMessages {
    var desiredKeys: [String]? { get set }
    var rootRecordDesiredKeys: [String]? { get set }
}

@objc protocol OperationSettings {
    func setRecordsToSave(_ records: [CKRecord]?)
    func setRecordIDsToDelete(_ ids: [CKRecord.ID]?)
    func setRecordZonesToSave(_ zones: [CKRecordZone]?)
    func setRecordZoneIDsToDelete(_ ids: [CKRecordZone.ID]?)
    func setRecordZoneIDs(_ ids: [CKRecordZone.ID]?)
    func setConfigurationsByRecordZoneID(_ configurations: NSDictionary?)
    func setPreviousServerChangeToken(_ token: CKServerChangeToken?)
    func setResultsLimit(_ limit: Int)
    func setSubscriptionsToSave(_ subscriptions: [CKSubscription]?)
    var subscriptionIDsToDelete: [String]? { get set }
    var subscriptionIDs: [String]? { get set }
    func setShareURLs(_ urls: [URL]?)
}

func settings(_ operation: AnyObject) -> OperationSettings {
    messages(operation, OperationSettings.self)
}

extension CKOperation {
    public typealias ID = String

    public var operationID: CKOperation.ID { messages(self, OperationMessages.self).operationID ?? "" }
}

extension CKQueryOperation {
    public var desiredKeys: [CKRecord.FieldKey]? {
        get { messages(self, KeysMessages.self).desiredKeys }
        set {
            let fields = messages(self, KeysMessages.self)
            fields.desiredKeys = newValue
        }
    }
}

extension CKFetchRecordsOperation {
    public var desiredKeys: [CKRecord.FieldKey]? {
        get { messages(self, KeysMessages.self).desiredKeys }
        set {
            let fields = messages(self, KeysMessages.self)
            fields.desiredKeys = newValue
        }
    }
}

extension CKFetchShareMetadataOperation {
    public var rootRecordDesiredKeys: [CKRecord.FieldKey]? {
        get { messages(self, KeysMessages.self).rootRecordDesiredKeys }
        set {
            let fields = messages(self, KeysMessages.self)
            fields.rootRecordDesiredKeys = newValue
        }
    }
}

extension CKFetchRecordZoneChangesOperation.ZoneConfiguration {
    public var desiredKeys: [CKRecord.FieldKey]? {
        get { messages(self, KeysMessages.self).desiredKeys }
        set {
            let fields = messages(self, KeysMessages.self)
            fields.desiredKeys = newValue
        }
    }

    public convenience init(
        previousServerChangeToken: CKServerChangeToken? = nil, resultsLimit: Int? = nil,
        desiredKeys: [CKRecord.FieldKey]? = nil
    ) {
        self.init()
        settings(self).setPreviousServerChangeToken(previousServerChangeToken)
        settings(self).setResultsLimit(resultsLimit ?? 0)
        self.desiredKeys = desiredKeys
    }
}

extension CKFetchRecordZoneChangesOperation {
    public convenience init(
        recordZoneIDs: [CKRecordZone.ID]? = nil,
        configurationsByRecordZoneID: [CKRecordZone.ID: CKFetchRecordZoneChangesOperation.ZoneConfiguration]? = nil
    ) {
        self.init()
        settings(self).setRecordZoneIDs(recordZoneIDs)
        settings(self).setConfigurationsByRecordZoneID(configurationsByRecordZoneID.map { $0 as NSDictionary })
    }
}

extension CKModifyRecordsOperation {
    public convenience init(recordsToSave: [CKRecord]? = nil, recordIDsToDelete: [CKRecord.ID]? = nil) {
        self.init()
        settings(self).setRecordsToSave(recordsToSave)
        settings(self).setRecordIDsToDelete(recordIDsToDelete)
    }
}

extension CKModifyRecordZonesOperation {
    public convenience init(
        recordZonesToSave: [CKRecordZone]? = nil, recordZoneIDsToDelete: [CKRecordZone.ID]? = nil
    ) {
        self.init()
        settings(self).setRecordZonesToSave(recordZonesToSave)
        settings(self).setRecordZoneIDsToDelete(recordZoneIDsToDelete)
    }
}

extension CKModifySubscriptionsOperation {
    public convenience init(
        subscriptionsToSave: [CKSubscription]? = nil, subscriptionIDsToDelete: [CKSubscription.ID]? = nil
    ) {
        self.init()
        settings(self).setSubscriptionsToSave(subscriptionsToSave)
        self.subscriptionIDsToDelete = subscriptionIDsToDelete
    }

    public var subscriptionIDsToDelete: [CKSubscription.ID]? {
        get { settings(self).subscriptionIDsToDelete }
        set {
            let fields = settings(self)
            fields.subscriptionIDsToDelete = newValue
        }
    }
}

extension CKFetchSubscriptionsOperation {
    public convenience init(subscriptionIDs: [CKSubscription.ID]) {
        self.init()
        self.subscriptionIDs = subscriptionIDs
    }

    public var subscriptionIDs: [CKSubscription.ID]? {
        get { settings(self).subscriptionIDs }
        set {
            let fields = settings(self)
            fields.subscriptionIDs = newValue
        }
    }
}
