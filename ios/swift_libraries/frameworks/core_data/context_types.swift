// Swift shapes for managed object contexts: queues, task kinds, notice names and running work.
//
// Used by games that save their data with CoreData.
// Uses CoreData's context calls and Swift concurrency.
//
// Main parts, in order: queue kind, running blocks, notice names and keys.

import Foundation
@_exported import CoreData

extension NSManagedObjectContext {
    public struct ConcurrencyType: Hashable, Equatable, RawRepresentable {
        public var rawValue: NSManagedObjectContextConcurrencyType

        public init(rawValue: NSManagedObjectContextConcurrencyType) { self.rawValue = rawValue }
    }

    public enum ScheduledTaskType {
        case immediate
        case enqueued
    }

    public nonisolated convenience init(_ type: ConcurrencyType) {
        self.init(concurrencyType: type.rawValue)
    }
}

extension NSManagedObjectContext.ConcurrencyType {
    public static let privateQueue = NSManagedObjectContext.ConcurrencyType(rawValue: .privateQueueConcurrencyType)
    public static let mainQueue = NSManagedObjectContext.ConcurrencyType(rawValue: .mainQueueConcurrencyType)
}

private struct Unchecked<Value>: @unchecked Sendable {
    let value: Value
}

// The C calls take blocks that cannot throw, so the result is carried out by hand; `rescue` lets a
// rethrowing caller pass the error on.
private func runAndWait<T>(
    _ run: (@escaping () -> Void) -> Void, _ block: () throws -> T, rescue: (Error) throws -> T
) rethrows -> T {
    var result: Result<T, Error>?
    withoutActuallyEscaping(block) { work in
        run { result = Result { try work() } }
    }
    switch result! {
    case .success(let value): return value
    case .failure(let error): return try rescue(error)
    }
}

private func unwrap<T>(_ result: Result<Unchecked<T>, Error>, rescue: (Error) throws -> T) rethrows -> T {
    switch result {
    case .success(let held): return held.value
    case .failure(let error): return try rescue(error)
    }
}

@objc private protocol BlockRunner: NSObjectProtocol {
    @objc(performBlock:)
    func runBlock(_ block: @escaping @Sendable () -> Void)
    @objc(performBlockAndWait:)
    func runBlockAndWait(_ block: () -> Void)
}

private func blockRunner(_ object: AnyObject) -> any BlockRunner {
    unsafeBitCast(object, to: (any BlockRunner).self)
}

extension NSManagedObjectContext {
    @preconcurrency public nonisolated func performAndWait<T>(_ block: @Sendable () throws -> T) rethrows -> T {
        try runAndWait({ blockRunner(self).runBlockAndWait($0) }, block, rescue: { throw $0 })
    }

    @preconcurrency public nonisolated func perform<T>(
        schedule: ScheduledTaskType = .immediate, _ block: @escaping @Sendable () throws -> T
    ) async rethrows -> T {
        // A task marked immediate runs at once when already on the context's queue.
        if schedule == .immediate, concurrencyType == .mainQueueConcurrencyType, Thread.isMainThread {
            return try block()
        }
        let result: Result<Unchecked<T>, Error> = await withCheckedContinuation { continuation in
            blockRunner(self).runBlock {
                continuation.resume(returning: Result { Unchecked(value: try block()) })
            }
        }
        return try unwrap(result, rescue: { throw $0 })
    }
}

extension NSPersistentStoreCoordinator {
    @preconcurrency public func performAndWait<T>(_ block: @Sendable () throws -> T) rethrows -> T {
        try runAndWait({ blockRunner(self).runBlockAndWait($0) }, block, rescue: { throw $0 })
    }

    @preconcurrency public func perform<T>(_ block: @escaping @Sendable () throws -> T) async rethrows -> T {
        let result: Result<Unchecked<T>, Error> = await withCheckedContinuation { continuation in
            blockRunner(self).runBlock {
                continuation.resume(returning: Result { Unchecked(value: try block()) })
            }
        }
        return try unwrap(result, rescue: { throw $0 })
    }
}

extension NSPersistentContainer {
    public class var defaultDirectoryURL: URL {
        defaultDirectoryURL()
    }

    public func performBackgroundTask<T>(_ block: @escaping (NSManagedObjectContext) throws -> T) async rethrows -> T {
        let context = newBackgroundContext()
        let held = Unchecked(value: block)
        return try await context.perform { try held.value(context) }
    }
}

extension NSManagedObjectContext {
    public static let willSaveObjectsNotification =
        Notification.Name(rawValue: "NSManagedObjectContextWillSaveNotification")
    public static let didSaveObjectsNotification =
        Notification.Name(rawValue: "NSManagedObjectContextDidSaveNotification")
    public static let didChangeObjectsNotification =
        Notification.Name(rawValue: "NSManagedObjectContextObjectsDidChangeNotification")
    public static let didSaveObjectIDsNotification =
        Notification.Name(rawValue: "NSManagedObjectContextDidSaveObjectIDsNotification")
    public static let didMergeChangesObjectIDsNotification =
        Notification.Name(rawValue: "NSManagedObjectContextDidMergeChangesObjectIDsNotification")

    public enum NotificationKey: String {
        case queryGeneration = "newQueryGeneration"
        case invalidatedAllObjects = "invalidatedAll"
        case insertedObjects = "inserted"
        case updatedObjects = "updated"
        case deletedObjects = "deleted"
        case refreshedObjects = "refreshed"
        case invalidatedObjects = "invalidated"
        case insertedObjectIDs = "inserted_objectIDs"
        case updatedObjectIDs = "updated_objectIDs"
        case deletedObjectIDs = "deleted_objectIDs"
        case refreshedObjectIDs = "refreshed_objectIDs"
        case invalidatedObjectIDs = "invalidated_objectIDs"
    }
}
