// Typed Swift messages for the notifications CoreData posts.
//
// Used by games that observe saves and store changes through NotificationCenter's messages.
// Uses Foundation's message protocols and the user info CoreData fills in.
//
// Main parts, in order: reading user info, store messages, object context messages, the cloud message.

@_exported import CoreData
import Foundation

private func objects(_ info: [AnyHashable: Any], _ key: String) -> Set<NSManagedObject> {
    info[key] as? Set<NSManagedObject> ?? []
}

private func identifiers(_ info: [AnyHashable: Any], _ key: String) -> Set<NSManagedObjectID> {
    info[key] as? Set<NSManagedObjectID> ?? []
}

private func stores(_ info: [AnyHashable: Any], _ key: String) -> [NSPersistentStore] {
    info[key] as? [NSPersistentStore] ?? []
}

private func changedStores(
    _ info: [AnyHashable: Any]
) -> (oldValue: NSPersistentStore, newValue: NSPersistentStore)? {
    guard let pair = info[NSUUIDChangedPersistentStoresKey] as? [Any], pair.count >= 2,
        let old = pair[0] as? NSPersistentStore, let new = pair[1] as? NSPersistentStore
    else { return nil }
    return (old, new)
}

extension NSPersistentStoreCoordinator {
    public struct StoresDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = NSPersistentStoreCoordinator

        public static var name: Notification.Name {
            Notification.Name(rawValue: "NSPersistentStoreCoordinatorStoresDidChangeNotification")
        }

        public let persistentStoreCoordinator: NSPersistentStoreCoordinator
        public var addedStores: [NSPersistentStore] {
            stores(info, "added")
        }
        public var removedStores: [NSPersistentStore] {
            stores(info, "removed")
        }
        public var uuidChangedStores: (oldValue: NSPersistentStore, newValue: NSPersistentStore)? {
            changedStores(info)
        }
        let info: [AnyHashable: Any]

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> StoresDidChangeMessage? {
            guard let persistentStoreCoordinator = notification.object as? NSPersistentStoreCoordinator
            else { return nil }
            return StoresDidChangeMessage(
                persistentStoreCoordinator: persistentStoreCoordinator,
                info: notification.userInfo ?? [:])
        }

        @MainActor public static func makeNotification(
            _ message: StoresDidChangeMessage
        ) -> Notification {
            Notification(name: name, object: message.persistentStoreCoordinator, userInfo: message.info)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<NSPersistentStoreCoordinator.StoresDidChangeMessage> {
    public static var storesDidChange:
        NotificationCenter.BaseMessageIdentifier<NSPersistentStoreCoordinator.StoresDidChangeMessage>
    {
        .init()
    }
}

extension NSPersistentStoreCoordinator {
    public struct StoresDidChangeAsyncMessage: NotificationCenter.AsyncMessage {
        public typealias Subject = NSPersistentStoreCoordinator

        public static var name: Notification.Name {
            Notification.Name(rawValue: "NSPersistentStoreCoordinatorStoresDidChangeNotification")
        }

        public let persistentStoreCoordinator: NSPersistentStoreCoordinator
        public var addedStores: [NSPersistentStore] {
            stores(info, "added")
        }
        public var removedStores: [NSPersistentStore] {
            stores(info, "removed")
        }
        public var uuidChangedStores: (oldValue: NSPersistentStore, newValue: NSPersistentStore)? {
            changedStores(info)
        }
        let info: [AnyHashable: Any]

        public static func makeMessage(
            _ notification: Notification
        ) -> StoresDidChangeAsyncMessage? {
            guard let persistentStoreCoordinator = notification.object as? NSPersistentStoreCoordinator
            else { return nil }
            return StoresDidChangeAsyncMessage(
                persistentStoreCoordinator: persistentStoreCoordinator,
                info: notification.userInfo ?? [:])
        }

        public static func makeNotification(
            _ message: StoresDidChangeAsyncMessage
        ) -> Notification {
            Notification(name: name, object: message.persistentStoreCoordinator, userInfo: message.info)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<NSPersistentStoreCoordinator.StoresDidChangeAsyncMessage> {
    public static var storesDidChangeAsync:
        NotificationCenter.BaseMessageIdentifier<NSPersistentStoreCoordinator.StoresDidChangeAsyncMessage>
    {
        .init()
    }
}

extension NSPersistentStoreCoordinator {
    public struct RemoteChangeMessage: NotificationCenter.AsyncMessage {
        public typealias Subject = NSPersistentStoreCoordinator

        public static var name: Notification.Name {
            Notification.Name(rawValue: "NSPersistentStoreRemoteChangeNotification")
        }

        public let persistentStoreCoordinator: NSPersistentStoreCoordinator
        public let storeUUID: String
        public let storeURL: URL
        public let historyToken: NSPersistentHistoryToken?

        public static func makeMessage(
            _ notification: Notification
        ) -> RemoteChangeMessage? {
            let info = notification.userInfo ?? [:]
            guard let persistentStoreCoordinator = notification.object as? NSPersistentStoreCoordinator
            else { return nil }
            return RemoteChangeMessage(
                persistentStoreCoordinator: persistentStoreCoordinator,
                storeUUID: info["storeUUID"] as? String ?? "",
                storeURL: info["storeURL"] as? URL ?? URL(fileURLWithPath: "/dev/null"),
                historyToken: info["historyToken"] as? NSPersistentHistoryToken)
        }

        public static func makeNotification(
            _ message: RemoteChangeMessage
        ) -> Notification {
            Notification(name: name, object: message.persistentStoreCoordinator)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<NSPersistentStoreCoordinator.RemoteChangeMessage> {
    public static var remoteChange:
        NotificationCenter.BaseMessageIdentifier<NSPersistentStoreCoordinator.RemoteChangeMessage>
    {
        .init()
    }
}

extension NSManagedObjectContext {
    public struct WillSaveMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = NSManagedObjectContext

        public static var name: Notification.Name {
            Notification.Name(rawValue: "NSManagedObjectContextWillSaveNotification")
        }

        public let context: NSManagedObjectContext

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> WillSaveMessage? {
            guard let context = notification.object as? NSManagedObjectContext
            else { return nil }
            return WillSaveMessage(
                context: context)
        }

        @MainActor public static func makeNotification(
            _ message: WillSaveMessage
        ) -> Notification {
            Notification(name: name, object: message.context)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.WillSaveMessage> {
    public static var willSave:
        NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.WillSaveMessage>
    {
        .init()
    }
}

extension NSManagedObjectContext {
    public struct DidSaveMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = NSManagedObjectContext

        public static var name: Notification.Name {
            Notification.Name(rawValue: "NSManagedObjectContextDidSaveNotification")
        }

        public let context: NSManagedObjectContext
        public var inserted: Set<NSManagedObject> {
            objects(info, "inserted")
        }
        public var updated: Set<NSManagedObject> {
            objects(info, "updated")
        }
        public var deleted: Set<NSManagedObject> {
            objects(info, "deleted")
        }
        public let queryGeneration: NSQueryGenerationToken?
        public let historyToken: NSPersistentHistoryToken?
        let info: [AnyHashable: Any]

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> DidSaveMessage? {
            let info = notification.userInfo ?? [:]
            guard let context = notification.object as? NSManagedObjectContext
            else { return nil }
            return DidSaveMessage(
                context: context,
                queryGeneration: info["newQueryGeneration"] as? NSQueryGenerationToken,
                historyToken: info["historyToken"] as? NSPersistentHistoryToken,
                info: notification.userInfo ?? [:])
        }

        @MainActor public static func makeNotification(
            _ message: DidSaveMessage
        ) -> Notification {
            Notification(name: name, object: message.context, userInfo: message.info)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.DidSaveMessage> {
    public static var didSave:
        NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.DidSaveMessage>
    {
        .init()
    }
}

extension NSManagedObjectContext {
    public struct ObjectsDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = NSManagedObjectContext

        public static var name: Notification.Name {
            Notification.Name(rawValue: "NSManagedObjectContextObjectsDidChangeNotification")
        }

        public let context: NSManagedObjectContext
        public var inserted: Set<NSManagedObject> {
            objects(info, "inserted")
        }
        public var updated: Set<NSManagedObject> {
            objects(info, "updated")
        }
        public var deleted: Set<NSManagedObject> {
            objects(info, "deleted")
        }
        public var refreshed: Set<NSManagedObject> {
            objects(info, "refreshed")
        }
        public var invalidated: Set<NSManagedObject> {
            objects(info, "invalidated")
        }
        public let invalidatedAll: Bool?
        let info: [AnyHashable: Any]

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> ObjectsDidChangeMessage? {
            let info = notification.userInfo ?? [:]
            guard let context = notification.object as? NSManagedObjectContext
            else { return nil }
            return ObjectsDidChangeMessage(
                context: context,
                invalidatedAll: info["invalidatedAll"] != nil ? true : nil,
                info: notification.userInfo ?? [:])
        }

        @MainActor public static func makeNotification(
            _ message: ObjectsDidChangeMessage
        ) -> Notification {
            Notification(name: name, object: message.context, userInfo: message.info)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.ObjectsDidChangeMessage> {
    public static var objectsDidChange:
        NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.ObjectsDidChangeMessage>
    {
        .init()
    }
}

extension NSManagedObjectContext {
    public struct DidSaveObjectIDsMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = NSManagedObjectContext

        public static var name: Notification.Name {
            Notification.Name(rawValue: "NSManagedObjectContextDidSaveObjectIDsNotification")
        }

        public let context: NSManagedObjectContext
        public let insertedIDs: Set<NSManagedObjectID>
        public let updatedIDs: Set<NSManagedObjectID>
        public let deletedIDs: Set<NSManagedObjectID>
        public let refreshedIDs: Set<NSManagedObjectID>
        public let invalidatedIDs: Set<NSManagedObjectID>
        public let queryGeneration: NSQueryGenerationToken?
        public let historyToken: NSPersistentHistoryToken?

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> DidSaveObjectIDsMessage? {
            let info = notification.userInfo ?? [:]
            guard let context = notification.object as? NSManagedObjectContext
            else { return nil }
            return DidSaveObjectIDsMessage(
                context: context,
                insertedIDs: identifiers(info, "inserted_objectIDs"),
                updatedIDs: identifiers(info, "updated_objectIDs"),
                deletedIDs: identifiers(info, "deleted_objectIDs"),
                refreshedIDs: identifiers(info, "refreshed_objectIDs"),
                invalidatedIDs: identifiers(info, "invalidated_objectIDs"),
                queryGeneration: info["newQueryGeneration"] as? NSQueryGenerationToken,
                historyToken: info["historyToken"] as? NSPersistentHistoryToken)
        }

        @MainActor public static func makeNotification(
            _ message: DidSaveObjectIDsMessage
        ) -> Notification {
            Notification(name: name, object: message.context)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.DidSaveObjectIDsMessage> {
    public static var didSaveObjectIDs:
        NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.DidSaveObjectIDsMessage>
    {
        .init()
    }
}

extension NSManagedObjectContext {
    public struct DidSaveObjectIDsAsyncMessage: NotificationCenter.AsyncMessage {
        public typealias Subject = NSManagedObjectContext

        public static var name: Notification.Name {
            Notification.Name(rawValue: "NSManagedObjectContextDidSaveObjectIDsNotification")
        }

        public let context: NSManagedObjectContext
        public let insertedIDs: Set<NSManagedObjectID>
        public let updatedIDs: Set<NSManagedObjectID>
        public let deletedIDs: Set<NSManagedObjectID>
        public let refreshedIDs: Set<NSManagedObjectID>
        public let invalidatedIDs: Set<NSManagedObjectID>
        public let queryGeneration: NSQueryGenerationToken?
        public let historyToken: NSPersistentHistoryToken?

        public static func makeMessage(
            _ notification: Notification
        ) -> DidSaveObjectIDsAsyncMessage? {
            let info = notification.userInfo ?? [:]
            guard let context = notification.object as? NSManagedObjectContext
            else { return nil }
            return DidSaveObjectIDsAsyncMessage(
                context: context,
                insertedIDs: identifiers(info, "inserted_objectIDs"),
                updatedIDs: identifiers(info, "updated_objectIDs"),
                deletedIDs: identifiers(info, "deleted_objectIDs"),
                refreshedIDs: identifiers(info, "refreshed_objectIDs"),
                invalidatedIDs: identifiers(info, "invalidated_objectIDs"),
                queryGeneration: info["newQueryGeneration"] as? NSQueryGenerationToken,
                historyToken: info["historyToken"] as? NSPersistentHistoryToken)
        }

        public static func makeNotification(
            _ message: DidSaveObjectIDsAsyncMessage
        ) -> Notification {
            Notification(name: name, object: message.context)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.DidSaveObjectIDsAsyncMessage> {
    public static var didSaveObjectIDsAsync:
        NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.DidSaveObjectIDsAsyncMessage>
    {
        .init()
    }
}

extension NSManagedObjectContext {
    public struct DidMergeChangesMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = NSManagedObjectContext

        public static var name: Notification.Name {
            Notification.Name(rawValue: "NSManagedObjectContextDidMergeChangesObjectIDsNotification")
        }

        public let context: NSManagedObjectContext
        public let insertedIDs: Set<NSManagedObjectID>
        public let updatedIDs: Set<NSManagedObjectID>
        public let deletedIDs: Set<NSManagedObjectID>
        public let refreshedIDs: Set<NSManagedObjectID>
        public let invalidatedIDs: Set<NSManagedObjectID>
        public let queryGeneration: NSQueryGenerationToken?
        public let historyToken: NSPersistentHistoryToken?

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> DidMergeChangesMessage? {
            let info = notification.userInfo ?? [:]
            guard let context = notification.object as? NSManagedObjectContext
            else { return nil }
            return DidMergeChangesMessage(
                context: context,
                insertedIDs: identifiers(info, "inserted_objectIDs"),
                updatedIDs: identifiers(info, "updated_objectIDs"),
                deletedIDs: identifiers(info, "deleted_objectIDs"),
                refreshedIDs: identifiers(info, "refreshed_objectIDs"),
                invalidatedIDs: identifiers(info, "invalidated_objectIDs"),
                queryGeneration: info["newQueryGeneration"] as? NSQueryGenerationToken,
                historyToken: info["historyToken"] as? NSPersistentHistoryToken)
        }

        @MainActor public static func makeNotification(
            _ message: DidMergeChangesMessage
        ) -> Notification {
            Notification(name: name, object: message.context)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.DidMergeChangesMessage> {
    public static var didMergeChanges:
        NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.DidMergeChangesMessage>
    {
        .init()
    }
}

extension NSManagedObjectContext {
    public struct DidMergeChangesAsyncMessage: NotificationCenter.AsyncMessage {
        public typealias Subject = NSManagedObjectContext

        public static var name: Notification.Name {
            Notification.Name(rawValue: "NSManagedObjectContextDidMergeChangesObjectIDsNotification")
        }

        public let context: NSManagedObjectContext
        public let insertedIDs: Set<NSManagedObjectID>
        public let updatedIDs: Set<NSManagedObjectID>
        public let deletedIDs: Set<NSManagedObjectID>
        public let refreshedIDs: Set<NSManagedObjectID>
        public let invalidatedIDs: Set<NSManagedObjectID>
        public let queryGeneration: NSQueryGenerationToken?
        public let historyToken: NSPersistentHistoryToken?

        public static func makeMessage(
            _ notification: Notification
        ) -> DidMergeChangesAsyncMessage? {
            let info = notification.userInfo ?? [:]
            guard let context = notification.object as? NSManagedObjectContext
            else { return nil }
            return DidMergeChangesAsyncMessage(
                context: context,
                insertedIDs: identifiers(info, "inserted_objectIDs"),
                updatedIDs: identifiers(info, "updated_objectIDs"),
                deletedIDs: identifiers(info, "deleted_objectIDs"),
                refreshedIDs: identifiers(info, "refreshed_objectIDs"),
                invalidatedIDs: identifiers(info, "invalidated_objectIDs"),
                queryGeneration: info["newQueryGeneration"] as? NSQueryGenerationToken,
                historyToken: info["historyToken"] as? NSPersistentHistoryToken)
        }

        public static func makeNotification(
            _ message: DidMergeChangesAsyncMessage
        ) -> Notification {
            Notification(name: name, object: message.context)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.DidMergeChangesAsyncMessage> {
    public static var didMergeChangesAsync:
        NotificationCenter.BaseMessageIdentifier<NSManagedObjectContext.DidMergeChangesAsyncMessage>
    {
        .init()
    }
}

extension NSPersistentCloudKitContainer {
    public struct EventChangedMessage: NotificationCenter.AsyncMessage {
        public typealias Subject = NSPersistentCloudKitContainer

        public static var name: NSNotification.Name {
            NSNotification.Name(rawValue: "NSPersistentCloudKitContainerEventChangedNotification")
        }

        public let event: NSPersistentCloudKitContainer.Event

        public static func makeMessage(_ notification: Notification) -> EventChangedMessage? {
            let key = "event"
            guard let event = notification.userInfo?[key] as? NSPersistentCloudKitContainer.Event else {
                return nil
            }
            return EventChangedMessage(event: event)
        }

        public static func makeNotification(_ message: EventChangedMessage) -> Notification {
            Notification(name: name, userInfo: ["event": message.event])
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<NSPersistentCloudKitContainer.EventChangedMessage> {
    public static var eventChanged:
        NotificationCenter.BaseMessageIdentifier<NSPersistentCloudKitContainer.EventChangedMessage>
    {
        .init()
    }
}
