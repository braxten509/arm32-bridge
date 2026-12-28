// Actors that own a context and do their work on its queue.
//
// Used by apps, through `@ModelActor`.
// Uses Swift's concurrency and a dispatch queue of their own.
//
// Main parts, in order: the protocols, what every model actor has, and the executor.

import Foundation

public protocol ModelActor: Actor {
    nonisolated var modelContainer: ModelContainer { get }
    nonisolated var modelExecutor: any ModelExecutor { get }
}

public protocol ModelExecutor: Executor {
    var modelContext: ModelContext { get }
}

public protocol SerialModelExecutor: ModelExecutor, SerialExecutor {}

extension ModelActor {
    nonisolated public var unownedExecutor: UnownedSerialExecutor {
        guard let serial = modelExecutor as? any SerialExecutor else {
            fatalError("A model actor's executor has to run one job at a time")
        }
        return serial.asUnownedSerialExecutor()
    }

    public var modelContext: ModelContext { modelExecutor.modelContext }
}

public class DefaultSerialModelExecutor: @unchecked Sendable, SerialModelExecutor {
    public final let modelContext: ModelContext
    private let queue = DispatchQueue(label: "SwiftData.ModelActor")

    public init(modelContext: ModelContext) {
        self.modelContext = modelContext
        // The context autosaves on the queue its actor runs on.
        modelContext.saveQueue = queue
        queue.setSpecific(key: ModelContext.queueKey, value: ObjectIdentifier(modelContext))
    }
}

extension DefaultSerialModelExecutor: SerialExecutor {
    public func enqueue(_ job: __owned ExecutorJob) {
        let unowned = UnownedJob(job)
        queue.async { unowned.runSynchronously(on: self.asUnownedSerialExecutor()) }
    }

    public func asUnownedSerialExecutor() -> UnownedSerialExecutor {
        UnownedSerialExecutor(ordinary: self)
    }
}

extension ModelActor {
    public subscript<T>(id: PersistentIdentifier, as type: T.Type) -> T? where T: PersistentModel {
        modelContext.lookUp(id) as? T
    }
}
