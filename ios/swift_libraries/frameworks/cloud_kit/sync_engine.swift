// `CKSyncEngine` for Swift: the engine, its delegate and its configuration.
//
// Used by Swift games. Uses Game Bridge's Objective-C sync engine, reached by its classes' names
// through `sync_messages.swift`, the types of `sync_options.swift` and the events of `sync_events.swift`.
//
// Main parts, in order: the delegate, the engine, its configuration, its calls with a completion
// handler, and the object that hands the Objective-C engine's questions to the delegate.

import Foundation

public protocol CKSyncEngineDelegate: AnyObject, Sendable {
    func handleEvent(_ event: CKSyncEngine.Event, syncEngine: CKSyncEngine) async
    func nextRecordZoneChangeBatch(
        _ context: CKSyncEngine.SendChangesContext, syncEngine: CKSyncEngine
    ) async -> CKSyncEngine.RecordZoneChangeBatch?
    func nextFetchChangesOptions(
        _ context: CKSyncEngine.FetchChangesContext, syncEngine: CKSyncEngine
    ) async -> CKSyncEngine.FetchChangesOptions
}

extension CKSyncEngineDelegate {
    public func nextFetchChangesOptions(
        _ context: CKSyncEngine.FetchChangesContext, syncEngine: CKSyncEngine
    ) async -> CKSyncEngine.FetchChangesOptions {
        context.options
    }
}

public final class CKSyncEngine: @unchecked Sendable {
    private let ownDatabase: CKDatabase
    private let ownState: State
    private let object: AnyObject
    private let bridge: EngineBridge

    public var database: CKDatabase { ownDatabase }
    public var state: State { ownState }

    public init(_ configuration: Configuration) {
        let bridge = EngineBridge(configuration.delegate)
        let given = madeObject("CKSyncEngineConfiguration")
        let settings = messages(given, SyncConfigurationMessages.self)
        settings.setDatabase(configuration.database)
        settings.setDelegate(bridge)
        settings.setAutomaticallySync(configuration.automaticallySync)
        settings.setSubscriptionID(configuration.subscriptionID)
        if let saved = configuration.stateSerialization {
            let serialization = madeObject("CKSyncEngineStateSerialization")
            messages(serialization, SyncSerializationMessages.self).setSavedState(saved.data)
            settings.setStateSerialization(serialization)
        }
        // The class is reached by name, so it is allocated and set up by selectors.
        let type = messages(objectClass("CKSyncEngine") as AnyObject, NSObjectProtocol.self)
        let allocated = type.perform(NSSelectorFromString("alloc"))!.takeUnretainedValue()
        let selector = NSSelectorFromString("initWithConfiguration:")
        let engine = messages(allocated, NSObjectProtocol.self).perform(selector, with: given)!.takeRetainedValue()
        object = engine
        ownDatabase = configuration.database
        ownState = State(messages(engine, SyncEngineMessages.self).state)
        self.bridge = bridge
        bridge.owner = self
    }

    public func fetchChanges(_ options: FetchChangesOptions = .init()) async throws {
        bridge.askedFetch = options
        try await withCheckedThrowingContinuation { ask(object, .fetch, $0) }
    }

    public func sendChanges(_ options: SendChangesOptions = .init()) async throws {
        bridge.sendOptions = options
        try await withCheckedThrowingContinuation { ask(object, .send, $0) }
    }

    public func cancelOperations() async {
        try? await withCheckedThrowingContinuation { ask(object, .cancel, $0) }
    }

    public struct Configuration {
        public var database: CKDatabase
        public var stateSerialization: CKSyncEngine.State.Serialization?
        public var delegate: any CKSyncEngineDelegate
        public var automaticallySync: Bool
        public var subscriptionID: CKSubscription.ID?

        public init(
            database: CKDatabase, stateSerialization: CKSyncEngine.State.Serialization?,
            delegate: any CKSyncEngineDelegate
        ) {
            self.database = database
            self.stateSerialization = stateSerialization
            self.delegate = delegate
            automaticallySync = true
        }
    }
}

private enum EngineCall {
    case fetch, send, cancel
}

/// Sends the engine a call that answers to a completion handler. Never inlined: Apple's compiler
/// crashes on a block made inside an `async` function.
@inline(never)
private func ask(_ object: AnyObject, _ call: EngineCall, _ continuation: CheckedContinuation<Void, Error>) {
    let engine = messages(object, SyncEngineMessages.self)
    let done: (NSError?) -> Void = { error in
        if let error {
            continuation.resume(throwing: swiftError(error))
        } else {
            continuation.resume()
        }
    }
    switch call {
    case .fetch: engine.fetchChanges(completionHandler: done)
    case .send: engine.sendChanges(completionHandler: done)
    case .cancel: engine.cancelOperations(completionHandler: done)
    }
}

extension CKSyncEngine: CustomStringConvertible {
    public var description: String { "<CKSyncEngine database=\(database.databaseScope.rawValue)>" }
}

extension CKSyncEngine.Configuration: CustomStringConvertible {
    public var description: String {
        "<CKSyncEngine.Configuration automaticallySync=\(automaticallySync)>"
    }
}

/// The Objective-C engine's delegate. It asks on the engine's own queue, which waits for Swift's answer.
final class EngineBridge: NSObject, @unchecked Sendable {
    weak var owner: CKSyncEngine?
    private let delegate: any CKSyncEngineDelegate
    /// The options of the game's own call; without one the delegate is asked.
    var askedFetch: CKSyncEngine.FetchChangesOptions?
    private var fetchOptions = CKSyncEngine.FetchChangesOptions()
    var sendOptions = CKSyncEngine.SendChangesOptions()

    init(_ delegate: any CKSyncEngineDelegate) {
        self.delegate = delegate
    }

    @objc(syncEngine:handleEvent:)
    func handle(_ engine: AnyObject, event: AnyObject) {
        guard let owner, let event = CKSyncEngine.Event(messages(event, SyncEventMessages.self), bridge: self)
        else { return }
        let delegate = delegate
        waitFor { await delegate.handleEvent(event, syncEngine: owner) }
    }

    @objc(syncEngine:nextRecordZoneChangeBatchForContext:)
    func nextBatch(_ engine: AnyObject, context: AnyObject) -> AnyObject? {
        guard let owner else { return nil }
        let asked = sendContext(context)
        let delegate = delegate
        let batch = waitFor { await delegate.nextRecordZoneChangeBatch(asked, syncEngine: owner) }
        let skipped = SkippedRecords.shared.take()
        if !skipped.isEmpty {
            owner.state.remove(pendingRecordZoneChanges: skipped.map { .saveRecord($0) })
        }
        guard let batch else { return nil }
        let made = madeObject("CKSyncEngineRecordZoneChangeBatch")
        let filled = messages(made, SyncBatchMessages.self)
        filled.setRecordsToSave(batch.recordsToSave)
        filled.setRecordIDsToDelete(batch.recordIDsToDelete)
        filled.setAtomicByZone(batch.atomicByZone)
        return made
    }

    private func reason(_ context: AnyObject) -> CKSyncEngine.SyncReason {
        messages(context, SyncContextMessages.self).reason == 1 ? .manual : .scheduled
    }

    func sendContext(_ context: AnyObject) -> CKSyncEngine.SendChangesContext {
        .init(reason: reason(context), options: sendOptions)
    }

    /// Before a fetch: its options are the game's call's, or what the delegate says.
    func beginningFetch(_ context: AnyObject) -> CKSyncEngine.FetchChangesContext {
        let reason = reason(context)
        let asked = askedFetch ?? CKSyncEngine.FetchChangesOptions()
        fetchOptions = asked
        if reason == .scheduled, let owner {
            let delegate = delegate
            let proposed = CKSyncEngine.FetchChangesContext(reason: reason, options: asked)
            fetchOptions = waitFor { await delegate.nextFetchChangesOptions(proposed, syncEngine: owner) }
        }
        return .init(reason: reason, options: fetchOptions)
    }

    func fetchContext(_ context: AnyObject) -> CKSyncEngine.FetchChangesContext {
        .init(reason: reason(context), options: fetchOptions)
    }
}

/// Holds the answer of work that another thread waits for.
private final class Answer<Value>: @unchecked Sendable {
    var value: Value?
}

/// Waits on this thread, one of the engine's own, for `work` to end.
private func waitFor<Value>(_ work: @escaping () async -> Value) -> Value {
    let done = DispatchSemaphore(value: 0)
    let answer = Answer<Value>()
    Task.detached {
        answer.value = await work()
        done.signal()
    }
    done.wait()
    return answer.value!
}
