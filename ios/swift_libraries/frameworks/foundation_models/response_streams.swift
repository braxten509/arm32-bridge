// A session's answer, whole or arriving piece by piece, and the tokens it took.
//
// Used by every request of a session.
// Uses the session's request loop.
//
// Main parts, in order: the response, the usage, the one producer behind a stream, then its snapshots.

import Foundation

extension LanguageModelSession {
    public struct Response<Content> where Content: Generable {
        public let content: Content
        public let rawContent: GeneratedContent
        public let transcriptEntries: ArraySlice<Transcript.Entry>
        public let usage: LanguageModelSession.Usage
    }

    public struct Usage: Sendable {
        public struct Input: Sendable {
            public var totalTokenCount: Int
            public var cachedTokenCount: Int

            public init(totalTokenCount: Int, cachedTokenCount: Int) {
                self.totalTokenCount = totalTokenCount
                self.cachedTokenCount = cachedTokenCount
            }
        }

        public struct Output: Sendable {
            public var totalTokenCount: Int
            public var reasoningTokenCount: Int

            public init(totalTokenCount: Int, reasoningTokenCount: Int) {
                self.totalTokenCount = totalTokenCount
                self.reasoningTokenCount = reasoningTokenCount
            }
        }

        public var input: Input
        public var output: Output
        public var metadata: [String: GeneratedContent]

        public init(input: Input, output: Output, metadata: [String: any ConvertibleToGeneratedContent] = [:]) {
            self.input = input
            self.output = output
            self.metadata = metadata.mapValues { $0.generatedContent }
        }

        public var totalTokenCount: Int {
            input.totalTokenCount + output.totalTokenCount
        }

        static var none: Usage {
            Usage(
                input: Input(totalTokenCount: 0, cachedTokenCount: 0),
                output: Output(totalTokenCount: 0, reasoningTokenCount: 0))
        }

        func adding(_ other: Usage) -> Usage {
            var sum = self
            sum.input.totalTokenCount += other.input.totalTokenCount
            sum.input.cachedTokenCount += other.input.cachedTokenCount
            sum.output.totalTokenCount += other.output.totalTokenCount
            sum.output.reasoningTokenCount += other.output.reasoningTokenCount
            sum.metadata.merge(other.metadata) { _, newer in newer }
            return sum
        }
    }

    public struct ResponseStream<Content> where Content: Generable {
        let producer: AnswerProducer

        init(source: @escaping AnswerSource) {
            producer = AnswerProducer(source)
        }
    }
}

/// One request of a stream: told of each answer so far, it gives the last one back.
typealias AnswerSource = @Sendable (@escaping @Sendable (SessionAnswer) -> Void) async throws -> SessionAnswer

/// Runs a stream's request once, however often it is read, and keeps what came of it.
///
/// The request starts with the first reader and is cancelled when the stream and its iterators are gone.
final class AnswerProducer: @unchecked Sendable {
    typealias Reader = AsyncThrowingStream<SessionAnswer, any Swift.Error>.Continuation

    private let lock = NSLock()
    private let source: AnswerSource
    private var work: Task<Void, Never>?
    private var latest: SessionAnswer?
    private var result: Result<SessionAnswer, any Swift.Error>?
    private var readers: [UUID: Reader] = [:]

    init(_ source: @escaping AnswerSource) {
        self.source = source
    }

    deinit {
        work?.cancel()
    }

    /// The answers from the newest one on; a finished request gives its last answer or its error.
    func read() -> AsyncThrowingStream<SessionAnswer, any Swift.Error> {
        let (stream, reader) = AsyncThrowingStream<SessionAnswer, any Swift.Error>.makeStream()
        let ticket = UUID()
        reader.onTermination = { [weak self] _ in self?.forget(ticket) }
        let done: Result<SessionAnswer, any Swift.Error>? = lock.withLock {
            if let result { return result }
            readers[ticket] = reader
            if let latest { reader.yield(latest) }
            if work == nil { start() }
            return nil
        }
        if let done { Self.close(reader, with: done) }
        return stream
    }

    func cancel() {
        let running = lock.withLock { work }
        running?.cancel()
    }

    /// Called with the lock held.
    private func start() {
        work = Task { [weak self, source] in
            do {
                let last = try await source { [weak self] answer in self?.publish(answer) }
                self?.settle(.success(last))
            } catch {
                self?.settle(.failure(error))
            }
        }
    }

    private func publish(_ answer: SessionAnswer) {
        lock.withLock {
            latest = answer
            for reader in readers.values {
                reader.yield(answer)
            }
        }
    }

    private func settle(_ outcome: Result<SessionAnswer, any Swift.Error>) {
        let waiting = lock.withLock {
            result = outcome
            let waiting = Array(readers.values)
            readers = [:]
            return waiting
        }
        // Outside the lock: finishing calls back into `forget`.
        for reader in waiting {
            Self.close(reader, with: outcome)
        }
    }

    private func forget(_ ticket: UUID) {
        lock.withLock { readers[ticket] = nil }
    }

    private static func close(_ reader: Reader, with outcome: Result<SessionAnswer, any Swift.Error>) {
        switch outcome {
        case .success(let last):
            reader.yield(last)
            reader.finish()
        case .failure(let error):
            reader.finish(throwing: error)
        }
    }
}

extension LanguageModelSession.Response: Sendable where Content: Sendable {}

extension LanguageModelSession.Response where Content == String {
    /// A response made of words the model already gave.
    init(text: String) {
        self.init(
            content: text, rawContent: GeneratedContent(kind: .string(text)), transcriptEntries: [],
            usage: .none)
    }
}

extension LanguageModelSession.Response {
    init(answer: SessionAnswer) throws {
        let content: Content
        do {
            content = try Content(answer.content)
        } catch {
            throw LanguageModelSession.GenerationError.decodingFailure(
                .init(debugDescription: "The model's answer does not fit \(Content.self)."))
        }
        self.init(
            content: content, rawContent: answer.content, transcriptEntries: ArraySlice(answer.entries),
            usage: answer.usage)
    }
}

extension LanguageModelSession.ResponseStream where Content == String {
    /// A stream that holds one finished response.
    init(finished: LanguageModelSession.Response<String>) {
        let answer = SessionAnswer(content: finished.rawContent, entries: [], usage: finished.usage)
        self.init(source: { _ in answer })
    }
}

extension LanguageModelSession.ResponseStream {
    public struct Snapshot {
        public var content: Content.PartiallyGenerated
        public var rawContent: GeneratedContent
        public var transcriptEntries: ArraySlice<Transcript.Entry>
        public var usage: LanguageModelSession.Usage
    }

    public struct AsyncIterator: AsyncIteratorProtocol {
        public typealias Element = LanguageModelSession.ResponseStream<Content>.Snapshot

        var stream: AsyncThrowingStream<SessionAnswer, any Swift.Error>.AsyncIterator
        let producer: AnswerProducer

        public mutating func next() async throws -> Element? {
            while let answer = try await stream.next() {
                if let made = LanguageModelSession.ResponseStream<Content>.snapshot(answer) {
                    return made
                }
            }
            // A cancelled reader ends here; its request goes with it.
            if Task.isCancelled { producer.cancel() }
            return nil
        }

        public mutating func next(isolation actor: isolated (any Actor)? = #isolation) async throws -> Element? {
            while let answer = try await stream.next(isolation: actor) {
                if let made = LanguageModelSession.ResponseStream<Content>.snapshot(answer) {
                    return made
                }
            }
            // A cancelled reader ends here; its request goes with it.
            if Task.isCancelled { producer.cancel() }
            return nil
        }
    }

    /// The snapshot for an answer so far; nil while there is too little to make one.
    static func snapshot(_ answer: SessionAnswer) -> Snapshot? {
        guard let content = try? Content.PartiallyGenerated(answer.content) else { return nil }
        return Snapshot(
            content: content, rawContent: answer.content, transcriptEntries: ArraySlice(answer.entries),
            usage: answer.usage)
    }
}

extension LanguageModelSession.ResponseStream: AsyncSequence {
    public typealias Element = LanguageModelSession.ResponseStream<Content>.Snapshot
    @_implements(AsyncSequence, Failure)
    public typealias __AsyncSequence_Failure = any Swift.Error

    public func makeAsyncIterator() -> AsyncIterator {
        AsyncIterator(stream: producer.read().makeAsyncIterator(), producer: producer)
    }

    public nonisolated(nonsending) func collect() async throws -> sending LanguageModelSession.Response<Content> {
        var last: SessionAnswer?
        for try await answer in producer.read() {
            last = answer
        }
        if Task.isCancelled {
            producer.cancel()
            throw CancellationError()
        }
        guard let last else {
            throw LanguageModelSession.GenerationError.decodingFailure(
                .init(debugDescription: "The model gave no answer."))
        }
        let response = try LanguageModelSession.Response<Content>(answer: last)
        return UnsafeBox(response).value
    }
}
