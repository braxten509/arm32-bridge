// How an app's own model answers: the request it gets and the channel it writes events into.
//
// Used by apps that bring a model, and by sessions that run it.
// Uses transcripts, schemas and options.
//
// Main parts, in order: the executor protocol, the request, the channel, then the events and actions.

import Foundation
import UniformTypeIdentifiers

public protocol LanguageModelExecutor: Sendable {
    associatedtype Configuration: Hashable, Sendable
    associatedtype Model: LanguageModel
    func prewarm(model: Self.Model, transcript: Transcript)
    init(configuration: Self.Configuration) throws
    nonisolated(nonsending) func respond(
        to request: LanguageModelExecutorGenerationRequest, model: Self.Model,
        streamingInto channel: LanguageModelExecutorGenerationChannel
    ) async throws
}

extension LanguageModelExecutor {
    public func prewarm(model: Self.Model, transcript: Transcript) {}
}

public struct LanguageModelExecutorGenerationRequest: Sendable {
    public var id: UUID
    public var transcript: Transcript
    public var enabledToolDefinitions: [Transcript.ToolDefinition]
    public var schema: GenerationSchema?
    public var generationOptions: GenerationOptions
    public var contextOptions: ContextOptions
    public var metadata: [String: GeneratedContent]

    public init(
        id: UUID, transcript: Transcript, enabledTools: [Transcript.ToolDefinition], schema: GenerationSchema? = nil,
        generationOptions: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any ConvertibleToGeneratedContent]
    ) {
        self.id = id
        self.transcript = transcript
        enabledToolDefinitions = enabledTools
        self.schema = schema
        self.generationOptions = generationOptions
        self.contextOptions = contextOptions
        self.metadata = metadata.mapValues { $0.generatedContent }
    }
}

/// Holds the events between the model that writes them and the session that reads them.
final class EventQueue: @unchecked Sendable {
    private let lock = NSLock()
    private var events: [LanguageModelExecutorGenerationChannel.Event] = []
    private typealias Reader = CheckedContinuation<LanguageModelExecutorGenerationChannel.Event?, Never>
    private var waiting: [(ticket: Int, reader: Reader)] = []
    private var tickets = 0
    private var ended = false

    func push(_ event: LanguageModelExecutorGenerationChannel.Event) {
        let reader = lock.withLock {
            () -> CheckedContinuation<LanguageModelExecutorGenerationChannel.Event?, Never>? in
            if ended { return nil }
            if waiting.isEmpty {
                events.append(event)
                return nil
            }
            return waiting.removeFirst().reader
        }
        reader?.resume(returning: event)
    }

    func end() {
        let readers = lock.withLock {
            ended = true
            let readers = waiting
            waiting = []
            return readers
        }
        for waiter in readers {
            waiter.reader.resume(returning: nil)
        }
    }

    /// Lets one waiting reader go, whose task was cancelled.
    private func leave(_ ticket: Int) {
        let reader = lock.withLock {
            () -> CheckedContinuation<LanguageModelExecutorGenerationChannel.Event?, Never>? in
            guard let index = waiting.firstIndex(where: { $0.ticket == ticket }) else { return nil }
            return waiting.remove(at: index).reader
        }
        reader?.resume(returning: nil)
    }

    func pop() async -> LanguageModelExecutorGenerationChannel.Event? {
        let ticket = lock.withLock {
            tickets += 1
            return tickets
        }
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                let ready: LanguageModelExecutorGenerationChannel.Event?? = lock.withLock {
                    if !events.isEmpty {
                        return .some(events.removeFirst())
                    }
                    if ended || Task.isCancelled {
                        return .some(nil)
                    }
                    waiting.append((ticket, continuation))
                    return .none
                }
                if let ready {
                    continuation.resume(returning: ready)
                }
            }
        } onCancel: {
            leave(ticket)
        }
    }
}

public struct LanguageModelExecutorGenerationChannel: AsyncSequence, Sendable {
    public typealias Element = LanguageModelExecutorGenerationChannel.Event
    @_implements(AsyncSequence, Failure)
    public typealias __AsyncSequence_Failure = any Swift.Error

    let queue: EventQueue

    public init() {
        queue = EventQueue()
    }

    public struct AsyncIterator: AsyncIteratorProtocol {
        public typealias Element = LanguageModelExecutorGenerationChannel.Event
        @_implements(AsyncIteratorProtocol, Failure)
        public typealias __AsyncIteratorProtocol_Failure = any Swift.Error

        let queue: EventQueue

        public mutating func next() async throws -> LanguageModelExecutorGenerationChannel.Event? {
            await queue.pop()
        }

        public mutating func next(
            isolation actor: isolated (any Actor)?
        ) async throws -> LanguageModelExecutorGenerationChannel.Event? {
            await queue.pop()
        }
    }

    public func makeAsyncIterator() -> AsyncIterator {
        AsyncIterator(queue: queue)
    }

    public nonisolated(nonsending) func send(_ event: Event) async {
        queue.push(event)
    }

    func receive() async -> Event? {
        await queue.pop()
    }

    func finish() {
        queue.end()
    }
}
