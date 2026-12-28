// What Swift adds to queries, subscriptions and their notifications.
//
// Used by Swift games. Uses the Objective-C classes by their selectors and their hidden initializers.
//
// Main parts, in order: record types, queries, subscriptions, and notification information.

import Foundation

@objc protocol RecordTypeMessages {
    var recordType: String? { get set }
}

@objc protocol SubscriptionMessages {
    var subscriptionID: String? { get }
}

@objc protocol NotificationInfoMessages {
    var alertBody: String? { get set }
    var alertLocalizationKey: String? { get set }
    var alertLocalizationArgs: [String]? { get set }
    var title: String? { get set }
    var titleLocalizationKey: String? { get set }
    var titleLocalizationArgs: [String]? { get set }
    var subtitle: String? { get set }
    var subtitleLocalizationKey: String? { get set }
    var subtitleLocalizationArgs: [String]? { get set }
    var alertActionLocalizationKey: String? { get set }
    var alertLaunchImage: String? { get set }
    var soundName: String? { get set }
    var desiredKeys: [String]? { get set }
    var category: String? { get set }
    var collapseIDKey: String? { get set }
    var shouldBadge: Bool { @objc(shouldBadge) get set }
    var shouldSendContentAvailable: Bool { @objc(shouldSendContentAvailable) get set }
    var shouldSendMutableContent: Bool { @objc(shouldSendMutableContent) get set }
}

extension CKQuery {
    public convenience init(recordType: CKRecord.RecordType, predicate: NSPredicate) {
        self.init(__recordType: recordType, predicate: predicate)
    }

    public var recordType: CKRecord.RecordType { messages(self, RecordTypeMessages.self).recordType ?? "" }
}

extension CKSubscription {
    public typealias ID = String

    public var subscriptionID: CKSubscription.ID {
        messages(self, SubscriptionMessages.self).subscriptionID ?? ""
    }
}

extension CKQuerySubscription {
    public convenience init(
        recordType: CKRecord.RecordType, predicate: NSPredicate, subscriptionID: CKSubscription.ID,
        options querySubscriptionOptions: CKQuerySubscription.Options = [
            .firesOnRecordCreation, .firesOnRecordUpdate, .firesOnRecordDeletion,
        ]
    ) {
        self.init(
            __recordType: recordType, predicate: predicate, subscriptionID: subscriptionID,
            options: querySubscriptionOptions)
    }

    public var recordType: CKRecord.RecordType? { messages(self, RecordTypeMessages.self).recordType }
}

extension CKRecordZoneSubscription {
    public convenience init(zoneID: CKRecordZone.ID, subscriptionID: CKSubscription.ID) {
        self.init(__zoneID: zoneID, subscriptionID: subscriptionID)
    }

    public var recordType: CKRecord.RecordType? {
        get { messages(self, RecordTypeMessages.self).recordType }
        set {
            var fields = messages(self, RecordTypeMessages.self)
            fields.recordType = newValue
        }
    }
}

extension CKDatabaseSubscription {
    public convenience init(subscriptionID: CKSubscription.ID) {
        self.init(__subscriptionID: subscriptionID)
    }

    public var recordType: CKRecord.RecordType? {
        get { messages(self, RecordTypeMessages.self).recordType }
        set {
            var fields = messages(self, RecordTypeMessages.self)
            fields.recordType = newValue
        }
    }
}

extension CKNotification {
    public var subscriptionID: CKSubscription.ID? { messages(self, SubscriptionMessages.self).subscriptionID }
}

extension CKSubscription.NotificationInfo {
    private var fields: NotificationInfoMessages { messages(self, NotificationInfoMessages.self) }

    private func change(_ work: (inout NotificationInfoMessages) -> Void) {
        var changed = fields
        work(&changed)
    }

    public var alertLocalizationArgs: [CKRecord.FieldKey]? {
        get { fields.alertLocalizationArgs }
        set { change { $0.alertLocalizationArgs = newValue } }
    }

    public var titleLocalizationArgs: [CKRecord.FieldKey]? {
        get { fields.titleLocalizationArgs }
        set { change { $0.titleLocalizationArgs = newValue } }
    }

    public var subtitleLocalizationArgs: [CKRecord.FieldKey]? {
        get { fields.subtitleLocalizationArgs }
        set { change { $0.subtitleLocalizationArgs = newValue } }
    }

    public var desiredKeys: [CKRecord.FieldKey]? {
        get { fields.desiredKeys }
        set { change { $0.desiredKeys = newValue } }
    }

    public convenience init(
        alertBody: String? = nil, alertLocalizationKey: String? = nil,
        alertLocalizationArgs: [CKRecord.FieldKey] = [], title: String? = nil,
        titleLocalizationKey: String? = nil, titleLocalizationArgs: [CKRecord.FieldKey] = [],
        subtitle: String? = nil, subtitleLocalizationKey: String? = nil,
        subtitleLocalizationArgs: [CKRecord.FieldKey] = [], alertActionLocalizationKey: String? = nil,
        alertLaunchImage: String? = nil, soundName: String? = nil, desiredKeys: [CKRecord.FieldKey] = [],
        shouldBadge: Bool = false, shouldSendContentAvailable: Bool = false,
        shouldSendMutableContent: Bool = false, category: String? = nil, collapseIDKey: String? = nil
    ) {
        self.init()
        change {
            $0.alertBody = alertBody
            $0.alertLocalizationKey = alertLocalizationKey
            $0.alertLocalizationArgs = alertLocalizationArgs
            $0.title = title
            $0.titleLocalizationKey = titleLocalizationKey
            $0.titleLocalizationArgs = titleLocalizationArgs
            $0.subtitle = subtitle
            $0.subtitleLocalizationKey = subtitleLocalizationKey
            $0.subtitleLocalizationArgs = subtitleLocalizationArgs
            $0.alertActionLocalizationKey = alertActionLocalizationKey
            $0.alertLaunchImage = alertLaunchImage
            $0.soundName = soundName
            $0.desiredKeys = desiredKeys
            $0.shouldBadge = shouldBadge
            $0.shouldSendContentAvailable = shouldSendContentAvailable
            $0.shouldSendMutableContent = shouldSendMutableContent
            $0.category = category
            $0.collapseIDKey = collapseIDKey
        }
    }
}
