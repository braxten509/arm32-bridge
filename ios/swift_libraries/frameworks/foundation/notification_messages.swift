// The messages of Foundation's own classes, the typed form of their notifications.
//
// Used by: apps that observe with `NotificationCenter.addObserver(of:for:)` and `messages(of:for:)`.
// Uses: the open source message types and the classes' notifications.
// Main parts, in order: what the open source part needs from the center, the messages without values, and the
//   messages with values; `notification_names.swift` has the names apps ask for them with.

import ObjectiveC

/// One observation, which ends when its token goes.
internal typealias _NSNotificationObserverToken = NotificationObservation

internal final class NotificationObservation : NSObject, @unchecked Sendable {
    let observer: NSObjectProtocol

    init(_ observer: NSObjectProtocol) { self.observer = observer }
}

/// Faults that a developer should see in the log.
internal struct CenterLog : Sendable {
    func fault(_ text: String) { NSLog("%@", text) }
}

extension NotificationCenter {
    internal static let logger = CenterLog()

    internal func _addObserver(
        _ name: Notification.Name, object: Any?, using block: @escaping @Sendable (Notification) -> Void
    ) -> _NSNotificationObserverToken {
        NotificationObservation(addObserver(forName: name, object: object, queue: nil, using: block))
    }

    internal func _removeObserver(_ token: _NSNotificationObserverToken) { removeObserver(token.observer) }

    /// The center's queue for messages that are taken by asynchronous code, made when first needed.
    internal func _getActorQueueManager() -> NSObject {
        objc_sync_enter(self)
        defer { objc_sync_exit(self) }
        let key = UnsafeRawPointer(Unmanaged.passUnretained(ActorQueueKey.shared).toOpaque())
        if let known = objc_getAssociatedObject(self, key) as? NSObject { return known }
        let made = _NotificationCenterActorQueueManager()
        objc_setAssociatedObject(self, key, made, .OBJC_ASSOCIATION_RETAIN)
        return made
    }
}

private final class ActorQueueKey : Sendable {
    static let shared = ActorQueueKey()
}

extension HTTPCookieStorage {
    public struct CookiesChangedMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = HTTPCookieStorage

        public static var name: Notification.Name { .NSHTTPCookieManagerCookiesChanged }

        public init() {}

        public static func makeMessage(_ notification: Notification) -> HTTPCookieStorage.CookiesChangedMessage? {
            CookiesChangedMessage()
        }
    }
}

extension UndoManager {
    public struct WillUndoChangeMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = UndoManager

        public static var name: Notification.Name { .NSUndoManagerWillUndoChange }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> UndoManager.WillUndoChangeMessage? {
            WillUndoChangeMessage()
        }
    }
}

extension UndoManager {
    public struct WillRedoChangeMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = UndoManager

        public static var name: Notification.Name { .NSUndoManagerWillRedoChange }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> UndoManager.WillRedoChangeMessage? {
            WillRedoChangeMessage()
        }
    }
}

extension UndoManager {
    public struct CheckpointMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = UndoManager

        public static var name: Notification.Name { .NSUndoManagerCheckpoint }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> UndoManager.CheckpointMessage? {
            CheckpointMessage()
        }
    }
}

extension UndoManager {
    public struct DidOpenUndoGroupMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = UndoManager

        public static var name: Notification.Name { .NSUndoManagerDidOpenUndoGroup }

        public init() {}

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> UndoManager.DidOpenUndoGroupMessage? {
            DidOpenUndoGroupMessage()
        }
    }
}

extension UndoManager {
    public struct WillCloseUndoGroupMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = UndoManager

        public static var name: Notification.Name { .NSUndoManagerWillCloseUndoGroup }

        public init() {}

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> UndoManager.WillCloseUndoGroupMessage? {
            WillCloseUndoGroupMessage()
        }
    }
}

extension NSMetadataQuery {
    public struct DidFinishGatheringMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = NSMetadataQuery

        public static var name: Notification.Name { .NSMetadataQueryDidFinishGathering }

        public init() {}

        public static func makeMessage(_ notification: Notification) -> NSMetadataQuery.DidFinishGatheringMessage? {
            DidFinishGatheringMessage()
        }
    }
}

extension NSMetadataQuery {
    public struct DidStartGatheringMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = NSMetadataQuery

        public static var name: Notification.Name { .NSMetadataQueryDidStartGathering }

        public init() {}

        public static func makeMessage(_ notification: Notification) -> NSMetadataQuery.DidStartGatheringMessage? {
            DidStartGatheringMessage()
        }
    }
}

extension Calendar {
    public struct CalendarDayChangedMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = Calendar

        public static var name: Notification.Name { .NSCalendarDayChanged }

        public init() {}

        public static func makeMessage(_ notification: Notification) -> Calendar.CalendarDayChangedMessage? {
            CalendarDayChangedMessage()
        }
    }
}

extension Date {
    public struct SystemClockDidChangeMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = Date

        public static var name: Notification.Name { .NSSystemClockDidChange }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Date.SystemClockDidChangeMessage? {
            SystemClockDidChangeMessage()
        }
    }
}

extension ProcessInfo {
    public struct PowerStateDidChangeMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = ProcessInfo

        public static var name: Notification.Name { .NSProcessInfoPowerStateDidChange }

        public init() {}

        public static func makeMessage(_ notification: Notification) -> ProcessInfo.PowerStateDidChangeMessage? {
            PowerStateDidChangeMessage()
        }
    }
}

extension ProcessInfo {
    public struct ThermalStateDidChangeMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = ProcessInfo

        public static var name: Notification.Name { ProcessInfo.thermalStateDidChangeNotification }

        public init() {}

        public static func makeMessage(_ notification: Notification) -> ProcessInfo.ThermalStateDidChangeMessage? {
            ThermalStateDidChangeMessage()
        }
    }
}

extension FileHandle {
    public struct DataAvailableMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = FileHandle

        public static var name: Notification.Name { .NSFileHandleDataAvailable }

        public init() {}

        public static func makeMessage(_ notification: Notification) -> FileHandle.DataAvailableMessage? {
            DataAvailableMessage()
        }
    }
}

extension Bundle {
    public struct DidLoadMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = Bundle

        public static var name: Notification.Name { Bundle.didLoadNotification }

        public init() {}

        public static func makeMessage(_ notification: Notification) -> Bundle.DidLoadMessage? { DidLoadMessage() }
    }
}

extension UserDefaults {
    public struct DidChangeMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = UserDefaults

        public static var name: Notification.Name { UserDefaults.didChangeNotification }

        public init() {}

        public static func makeMessage(_ notification: Notification) -> UserDefaults.DidChangeMessage? {
            DidChangeMessage()
        }
    }
}

extension UserDefaults {
    public struct SizeLimitExceededMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = UserDefaults

        public static var name: Notification.Name { UserDefaults.sizeLimitExceededNotification }

        public init() {}

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> UserDefaults.SizeLimitExceededMessage? {
            SizeLimitExceededMessage()
        }
    }
}

extension Port {
    public struct DidBecomeInvalidMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = Port

        public static var name: Notification.Name { Port.didBecomeInvalidNotification }

        public init() {}

        public static func makeMessage(_ notification: Notification) -> Port.DidBecomeInvalidMessage? {
            DidBecomeInvalidMessage()
        }
    }
}

extension Locale {
    public struct CurrentLocaleDidChangeMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = Locale

        public static var name: Notification.Name { NSLocale.currentLocaleDidChangeNotification }

        public init() {}

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> Locale.CurrentLocaleDidChangeMessage? {
            CurrentLocaleDidChangeMessage()
        }
    }
}

extension FileManager {
    public struct UbiquityIdentityDidChangeMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = FileManager

        public static var name: Notification.Name { .NSUbiquityIdentityDidChange }

        public init() {}

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> FileManager.UbiquityIdentityDidChangeMessage? {
            UbiquityIdentityDidChangeMessage()
        }
    }
}

extension NSBundleResourceRequest {
    public struct LowDiskSpaceMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = NSBundleResourceRequest

        public static var name: Notification.Name { .NSBundleResourceRequestLowDiskSpace }

        public init() {}

        public static func makeMessage(_ notification: Notification) -> NSBundleResourceRequest.LowDiskSpaceMessage? {
            LowDiskSpaceMessage()
        }
    }
}

extension NSExtensionContext {
    public struct DidBecomeActiveMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = NSExtensionContext

        public static var name: Notification.Name { .NSExtensionHostDidBecomeActive }

        public init() {}

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> NSExtensionContext.DidBecomeActiveMessage? {
            DidBecomeActiveMessage()
        }
    }
}

extension NSExtensionContext {
    public struct DidEnterBackgroundMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = NSExtensionContext

        public static var name: Notification.Name { .NSExtensionHostDidEnterBackground }

        public init() {}

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> NSExtensionContext.DidEnterBackgroundMessage? {
            DidEnterBackgroundMessage()
        }
    }
}

extension NSExtensionContext {
    public struct WillEnterForegroundMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = NSExtensionContext

        public static var name: Notification.Name { .NSExtensionHostWillEnterForeground }

        public init() {}

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> NSExtensionContext.WillEnterForegroundMessage? {
            WillEnterForegroundMessage()
        }
    }
}

extension NSExtensionContext {
    public struct WillResignActiveMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = NSExtensionContext

        public static var name: Notification.Name { .NSExtensionHostWillResignActive }

        public init() {}

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> NSExtensionContext.WillResignActiveMessage? {
            WillResignActiveMessage()
        }
    }
}

extension UndoManager {
    public struct DidUndoChangeMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = UndoManager

        public static var name: Notification.Name { .NSUndoManagerDidUndoChange }

        /// Whether the change can be thrown away.
        public var groupIsDiscardable: Bool

        public init(groupIsDiscardable: Bool) { self.groupIsDiscardable = groupIsDiscardable }

        @MainActor public static func makeMessage(_ notification: Notification) -> UndoManager.DidUndoChangeMessage? {
            DidUndoChangeMessage(
                groupIsDiscardable: notification.userInfo?[NSUndoManagerGroupIsDiscardableKey] as? Bool ?? false
            )
        }

        @MainActor public static func makeNotification(_ message: UndoManager.DidUndoChangeMessage) -> Notification {
            Notification(name: name, userInfo: [NSUndoManagerGroupIsDiscardableKey: message.groupIsDiscardable])
        }
    }
}

extension UndoManager {
    public struct DidRedoChangeMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = UndoManager

        public static var name: Notification.Name { .NSUndoManagerDidRedoChange }

        /// Whether the change can be thrown away.
        public var groupIsDiscardable: Bool

        public init(groupIsDiscardable: Bool) { self.groupIsDiscardable = groupIsDiscardable }

        @MainActor public static func makeMessage(_ notification: Notification) -> UndoManager.DidRedoChangeMessage? {
            DidRedoChangeMessage(
                groupIsDiscardable: notification.userInfo?[NSUndoManagerGroupIsDiscardableKey] as? Bool ?? false
            )
        }

        @MainActor public static func makeNotification(_ message: UndoManager.DidRedoChangeMessage) -> Notification {
            Notification(name: name, userInfo: [NSUndoManagerGroupIsDiscardableKey: message.groupIsDiscardable])
        }
    }
}

extension UndoManager {
    public struct DidCloseUndoGroupMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = UndoManager

        public static var name: Notification.Name { .NSUndoManagerDidCloseUndoGroup }

        /// Whether the change can be thrown away.
        public var groupIsDiscardable: Bool

        public init(groupIsDiscardable: Bool) { self.groupIsDiscardable = groupIsDiscardable }

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> UndoManager.DidCloseUndoGroupMessage? {
            DidCloseUndoGroupMessage(
                groupIsDiscardable: notification.userInfo?[NSUndoManagerGroupIsDiscardableKey] as? Bool ?? false
            )
        }

        @MainActor public static func makeNotification(
            _ message: UndoManager.DidCloseUndoGroupMessage
        ) -> Notification {
            Notification(name: name, userInfo: [NSUndoManagerGroupIsDiscardableKey: message.groupIsDiscardable])
        }
    }
}

extension TimeZone {
    public struct SystemTimeZoneDidChangeMessage : NotificationCenter.MainActorMessage, Sendable {
        public typealias Subject = TimeZone

        public static var name: Notification.Name { .NSSystemTimeZoneDidChange }

        public var previousTimeZone: TimeZone?

        public init(previousTimeZone: TimeZone?) { self.previousTimeZone = previousTimeZone }

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> TimeZone.SystemTimeZoneDidChangeMessage? {
            SystemTimeZoneDidChangeMessage(previousTimeZone: notification.object as? TimeZone)
        }
    }
}

/// What a file handle's notification carries: the item it read or the error that stopped it.
private func item<Item>(_ notification: Notification, _ key: String) -> Result<Item, POSIXError>? {
    if let error = notification.userInfo?["NSFileHandleError"] as? Int,
        let code = POSIXErrorCode(rawValue: Int32(error)), error != 0 {
        return .failure(POSIXError(code))
    }
    return (notification.userInfo?[key] as? Item).map { .success($0) }
}

private func notification<Item>(
    _ name: Notification.Name, _ key: String, _ item: Result<Item, POSIXError>
) -> Notification {
    switch item {
    case .success(let item): Notification(name: name, userInfo: [key: item])
    case .failure(let error): Notification(name: name, userInfo: ["NSFileHandleError": Int(error.code.rawValue)])
    }
}

extension FileHandle {
    public struct ConnectionAcceptedMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = FileHandle

        public static var name: Notification.Name { .NSFileHandleConnectionAccepted }

        public var fileHandleItem: Result<FileHandle, POSIXError>

        public init(fileHandleItem: Result<FileHandle, POSIXError>) { self.fileHandleItem = fileHandleItem }

        public static func makeMessage(_ notification: Notification) -> FileHandle.ConnectionAcceptedMessage? {
            item(notification, NSFileHandleNotificationFileHandleItem).map {
                ConnectionAcceptedMessage(fileHandleItem: $0)
            }
        }

        public static func makeNotification(_ message: FileHandle.ConnectionAcceptedMessage) -> Notification {
            notification(name, NSFileHandleNotificationFileHandleItem, message.fileHandleItem)
        }
    }
}

extension FileHandle {
    public struct ReadToEndOfFileCompletionMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = FileHandle

        public static var name: Notification.Name { .NSFileHandleReadToEndOfFileCompletion }

        public var dataItem: Result<Data, POSIXError>

        public init(dataItem: Result<Data, POSIXError>) { self.dataItem = dataItem }

        public static func makeMessage(_ notification: Notification) -> FileHandle.ReadToEndOfFileCompletionMessage? {
            item(notification, NSFileHandleNotificationDataItem).map { ReadToEndOfFileCompletionMessage(dataItem: $0) }
        }

        public static func makeNotification(_ message: FileHandle.ReadToEndOfFileCompletionMessage) -> Notification {
            notification(name, NSFileHandleNotificationDataItem, message.dataItem)
        }
    }
}

extension FileHandle {
    public struct ReadCompletionMessage : NotificationCenter.AsyncMessage {
        public typealias Subject = FileHandle

        public static var name: Notification.Name { FileHandle.readCompletionNotification }

        public var dataItem: Result<Data, POSIXError>

        public init(dataItem: Result<Data, POSIXError>) { self.dataItem = dataItem }

        public static func makeMessage(_ notification: Notification) -> FileHandle.ReadCompletionMessage? {
            item(notification, NSFileHandleNotificationDataItem).map { ReadCompletionMessage(dataItem: $0) }
        }

        public static func makeNotification(_ message: FileHandle.ReadCompletionMessage) -> Notification {
            notification(name, NSFileHandleNotificationDataItem, message.dataItem)
        }
    }
}
