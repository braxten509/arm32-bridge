// Lets SwiftUI watch managed objects and read their values by name.
//
// Used by games whose SwiftUI screens show saved objects.
// Uses CoreData's change notification and Combine's publisher.
//
// Main parts, in order: watching changes, the publisher, key reading, small context conveniences.

import Combine
import Foundation
import ObjectiveC
@_exported import CoreData

private var publisherKey: UInt8 = 0

// One observer for the whole app tells each changed object's publisher, installed on first use.
private let changeObserver: NSObjectProtocol = NotificationCenter.default.addObserver(
    forName: Notification.Name(rawValue: "NSManagedObjectContextObjectsDidChangeNotification"),
    object: nil, queue: nil
) { notification in
    for key in ["updated", "deleted", "refreshed", "invalidated"] {
        for object in notification.userInfo?[key] as? Set<NSManagedObject> ?? [] {
            let held = objc_getAssociatedObject(object, &publisherKey)
            (held as? ObservableObjectPublisher)?.send()
        }
    }
}

extension NSManagedObject: ObservableObject {
    nonisolated public var objectWillChange: ObservableObjectPublisher {
        _ = changeObserver
        if let held = objc_getAssociatedObject(self, &publisherKey) as? ObservableObjectPublisher {
            return held
        }
        let publisher = ObservableObjectPublisher()
        objc_setAssociatedObject(self, &publisherKey, publisher, .OBJC_ASSOCIATION_RETAIN)
        return publisher
    }
}

extension NSManagedObject {
    @_disfavoredOverload @objc dynamic public class func fetchRequest() -> NSFetchRequest<NSFetchRequestResult> {
        NSFetchRequest<NSFetchRequestResult>(entityName: entity().name ?? "")
    }

    nonisolated public subscript(key: String) -> Any? {
        get { value(forKey: key) }
        set { setValue(newValue, forKey: key) }
    }
}

extension NSExpressionDescription {
    public var resultType: NSAttributeDescription.AttributeType {
        get { NSAttributeDescription.AttributeType(rawValue: expressionResultType) }
        set { expressionResultType = newValue.rawValue }
    }
}

extension NSMigrationManager {
    public func migrateStore(
        from sourceURL: URL, type sourceType: NSPersistentStore.StoreType,
        options sourceOptions: [AnyHashable: Any]? = nil, mapping: NSMappingModel, to destinationURL: URL,
        type destinationType: NSPersistentStore.StoreType, options destinationOptions: [AnyHashable: Any]? = nil
    ) throws {
        try migrateStore(
            from: sourceURL, sourceType: sourceType.rawValue, options: sourceOptions, with: mapping,
            toDestinationURL: destinationURL, destinationType: destinationType.rawValue,
            destinationOptions: destinationOptions)
    }
}

extension NSLightweightMigrationStage {
    public convenience init(_ checksums: [String]) {
        self.init(__versionChecksums: checksums)
    }
}

extension NSStagedMigrationManager {
    public convenience init(_ stages: [NSMigrationStage]) {
        self.init(__migrationStages: stages)
    }
}

extension NSCoreDataCoreSpotlightDelegate {
    public static let indexDidUpdateNotification =
        Notification.Name(rawValue: "NSCoreDataCoreSpotlightDelegateIndexDidUpdateNotification")

    public struct IndexDidUpdateMessage: NotificationCenter.AsyncMessage {
        public typealias Subject = NSCoreDataCoreSpotlightDelegate

        public static var name: Notification.Name { NSCoreDataCoreSpotlightDelegate.indexDidUpdateNotification }

        public let storeUUID: String
        public let historyToken: NSPersistentHistoryToken?

        public static func makeMessage(_ notification: Notification) -> IndexDidUpdateMessage? {
            guard let storeUUID = notification.userInfo?["NSStoreUUID"] as? String else { return nil }
            return IndexDidUpdateMessage(
                storeUUID: storeUUID,
                historyToken: notification.userInfo?["NSPersistentHistoryTokenKey"] as? NSPersistentHistoryToken)
        }

        public static func makeNotification(_ message: IndexDidUpdateMessage) -> Notification {
            var info: [AnyHashable: Any] = ["NSStoreUUID": message.storeUUID]
            info["NSPersistentHistoryTokenKey"] = message.historyToken
            return Notification(name: name, object: nil, userInfo: info)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<NSCoreDataCoreSpotlightDelegate.IndexDidUpdateMessage> {
    public static var indexDidUpdate:
        NotificationCenter.BaseMessageIdentifier<NSCoreDataCoreSpotlightDelegate.IndexDidUpdateMessage>
    {
        .init()
    }
}
