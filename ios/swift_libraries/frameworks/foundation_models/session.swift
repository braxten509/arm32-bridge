// A conversation with a model: its record, its tools and the carrying out of one request.
//
// Used by apps that ask a model for answers.
// Uses language models, their executors, tools, transcripts and dynamic instructions.
//
// Main parts, in order: the session's state, its makers, the request loop, tool calls and feedback.

import Foundation
import Observation

/// What a session asks of the model for one turn.
struct SessionTurn {
    var instructions: Instructions?
    var tools: [any Tool] = []
    var model: (any LanguageModel)?
    var options: GenerationOptions?
    var profile: ProfileSettings?
    var lifecycles: [Lifecycle] = []
}

/// What one request gives: the content, the entries it added and the tokens it took.
struct SessionAnswer: Sendable {
    var content: GeneratedContent
    var entries: [Transcript.Entry]
    var usage: LanguageModelSession.Usage
}

struct SessionMemory {
    var transcript = Transcript()
    var isResponding = false
    var usage = LanguageModelSession.Usage.none
    var errorPolicy: TranscriptErrorHandlingPolicy?
    var lifecycles: [Lifecycle] = []
}

/// How many times in one request tools may be called before the session gives up.
private let toolRounds = 32

final public class LanguageModelSession {
    let lock = NSLock()
    var state = SessionMemory()
    let registrar = ObservationRegistrar()
    let base: any LanguageModel
    let tools: [any Tool]
    /// Reads the instructions, tools and settings anew for each turn of a dynamic session.
    var turn: (() -> SessionTurn)?
    let values = SessionPropertyValues()

    public final var transcript: Transcript {
        get {
            registrar.access(self, keyPath: \.transcript)
            return lock.withLock { state.transcript }
        }
        _modify {
            registrar.willSet(self, keyPath: \.transcript)
            var changed = lock.withLock { state.transcript }
            defer {
                lock.withLock { state.transcript = changed }
                registrar.didSet(self, keyPath: \.transcript)
            }
            yield &changed
        }
    }

    public final var transcriptErrorHandlingPolicy: TranscriptErrorHandlingPolicy? {
        get { lock.withLock { state.errorPolicy } }
        set { lock.withLock { state.errorPolicy = newValue } }
    }

    public final var isResponding: Bool {
        registrar.access(self, keyPath: \.isResponding)
        return lock.withLock { state.isResponding }
    }

    public final var usage: Usage {
        registrar.access(self, keyPath: \.usage)
        return lock.withLock { state.usage }
    }

    public final var properties: SessionPropertyValues {
        values
    }

    init(model: any LanguageModel, tools: [any Tool], transcript: Transcript) {
        base = model
        self.tools = tools
        state.transcript = transcript
        values.session = self
    }

    static func opening(_ instructions: Instructions?, _ tools: [any Tool]) -> Transcript {
        let pieces = instructions?.pieces ?? []
        if pieces.isEmpty && tools.isEmpty {
            return Transcript()
        }
        let entry = Transcript.Instructions(
            segments: segments(of: pieces), toolDefinitions: tools.map { Transcript.ToolDefinition(tool: $0) })
        return Transcript(entries: [.instructions(entry)])
    }

    @_disfavoredOverload
    public convenience init(
        model: SystemLanguageModel = .default, tools: [any Tool] = [], instructions: String? = nil
    ) {
        let made = instructions.map { Instructions($0) }
        self.init(model: model as any LanguageModel, tools: tools, transcript: Self.opening(made, tools))
    }

    public convenience init(
        model: SystemLanguageModel = .default, tools: [any Tool] = [],
        @InstructionsBuilder instructions: () throws -> Instructions
    ) rethrows {
        let made = try instructions()
        self.init(model: model as any LanguageModel, tools: tools, transcript: Self.opening(made, tools))
    }

    public convenience init(
        model: SystemLanguageModel = .default, tools: [any Tool] = [], instructions: Instructions? = nil
    ) {
        self.init(model: model as any LanguageModel, tools: tools, transcript: Self.opening(instructions, tools))
    }

    public convenience init(model: SystemLanguageModel = .default, tools: [any Tool] = [], transcript: Transcript) {
        self.init(model: model as any LanguageModel, tools: tools, transcript: transcript)
    }

    public convenience init<Failure>(
        model: some LanguageModel, tools: [any Tool] = [],
        @InstructionsBuilder instructions: () throws(Failure) -> Instructions
    ) throws(Failure) where Failure: Swift.Error {
        let made = try instructions()
        self.init(model: model as any LanguageModel, tools: tools, transcript: Self.opening(made, tools))
    }

    public convenience init(model: some LanguageModel, tools: [any Tool] = [], transcript: Transcript) {
        self.init(model: model as any LanguageModel, tools: tools, transcript: transcript)
    }

    public convenience init(model: some LanguageModel, tools: [any Tool] = [], instructions: Instructions? = nil) {
        self.init(model: model as any LanguageModel, tools: tools, transcript: Self.opening(instructions, tools))
    }

    @_disfavoredOverload
    public convenience init(model: some LanguageModel, tools: [any Tool] = [], instructions: String? = nil) {
        let made = instructions.map { Instructions($0) }
        self.init(model: model as any LanguageModel, tools: tools, transcript: Self.opening(made, tools))
    }

    public convenience init(
        profile: sending some DynamicProfile, history: some Collection<Transcript.Entry> = []
    ) {
        self.init(
            model: SystemLanguageModel.default as any LanguageModel, tools: [],
            transcript: Transcript(entries: history))
        let held = UnsafeBox(profile)
        let kept = self.values
        turn = { SessionPropertyValues.$current.withValue(kept) { turnOf(profile: held.value) } }
    }

    public convenience init(
        model: some LanguageModel = SystemLanguageModel.default, dynamicInstructions: sending some DynamicInstructions,
        history: some Collection<Transcript.Entry> = []
    ) {
        self.init(model: model as any LanguageModel, tools: [], transcript: Transcript(entries: history))
        let held = UnsafeBox(dynamicInstructions)
        let kept = self.values
        turn = { SessionPropertyValues.$current.withValue(kept) { turnOf(instructions: held.value) } }
    }

    public final func prewarm(promptPrefix: Prompt? = nil) {
        func warm<Model: LanguageModel>(_ model: Model, _ transcript: Transcript) {
            guard let executor = try? Model.Executor(configuration: model.executorConfiguration) else { return }
            executor.prewarm(model: model, transcript: transcript)
        }
        warm(base, lock.withLock { state.transcript })
    }

    @discardableResult
    public final func logFeedbackAttachment(
        sentiment: LanguageModelFeedback.Sentiment?, issues: [LanguageModelFeedback.Issue] = [],
        desiredOutput: Transcript.Entry? = nil
    ) -> Data {
        var report: [String: String] = [:]
        if let sentiment { report["sentiment"] = "\(sentiment)" }
        report["issues"] = issues.map { "\($0.category): \($0.explanation ?? "")" }.joined(separator: "\n")
        if let desiredOutput { report["desired"] = "\(desiredOutput)" }
        report["transcript"] = lock.withLock { state.transcript }.map { "\($0)" }.joined(separator: "\n")
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        return (try? encoder.encode(report)) ?? Data()
    }

    /// The same report, with the wished-for answer given as words.
    @discardableResult
    public final func logFeedbackAttachment(
        sentiment: LanguageModelFeedback.Sentiment?, issues: [LanguageModelFeedback.Issue] = [],
        desiredResponseText: String?
    ) -> Data {
        let segment = desiredResponseText.map { Transcript.Segment.text(Transcript.TextSegment(content: $0)) }
        return logFeedbackAttachment(sentiment: sentiment, issues: issues, desiredOutput: wished(segment))
    }

    /// The same report, with the wished-for answer given as structured content.
    @discardableResult
    public final func logFeedbackAttachment(
        sentiment: LanguageModelFeedback.Sentiment?, issues: [LanguageModelFeedback.Issue] = [],
        desiredResponseContent: (any ConvertibleToGeneratedContent)?
    ) -> Data {
        let segment = desiredResponseContent.map { wanted in
            Transcript.Segment.structure(Transcript.StructuredSegment(
                schemaName: String(describing: type(of: wanted)), content: wanted.generatedContent))
        }
        return logFeedbackAttachment(sentiment: sentiment, issues: issues, desiredOutput: wished(segment))
    }

    private func wished(_ segment: Transcript.Segment?) -> Transcript.Entry? {
        segment.map { .response(Transcript.Response(assetIDs: [], segments: [$0])) }
    }

    private func begin() throws {
        registrar.willSet(self, keyPath: \.isResponding)
        let busy = lock.withLock {
            let busy = state.isResponding
            state.isResponding = true
            return busy
        }
        registrar.didSet(self, keyPath: \.isResponding)
        if busy {
            throw GenerationError.concurrentRequests(.init(debugDescription: "The session is already answering."))
        }
    }

    private func finish() {
        registrar.willSet(self, keyPath: \.isResponding)
        lock.withLock { state.isResponding = false }
        registrar.didSet(self, keyPath: \.isResponding)
    }

    private func record(_ entry: Transcript.Entry) {
        registrar.willSet(self, keyPath: \.transcript)
        lock.withLock { state.transcript.entries.append(entry) }
        registrar.didSet(self, keyPath: \.transcript)
    }

    private func count(_ used: Usage) {
        registrar.willSet(self, keyPath: \.usage)
        lock.withLock { state.usage = state.usage.adding(used) }
        registrar.didSet(self, keyPath: \.usage)
    }

    /// Carries out one request: the model answers, tools it calls run, until it answers in words.
    nonisolated(nonsending) func run(
        _ prompt: Prompt, schema: GenerationSchema?, options: GenerationOptions, context: ContextOptions,
        metadata: [String: any ConvertibleToGeneratedContent], partial: (@Sendable (SessionAnswer) -> Void)?
    ) async throws -> SessionAnswer {
        let now = turn?() ?? SessionTurn()
        let model = now.model ?? base
        if model is SystemLanguageModel || model is PrivateCloudComputeLanguageModel {
            throw model is SystemLanguageModel
                ? assetsMissing() as any Swift.Error
                : PrivateCloudComputeLanguageModel.Error.serviceUnavailable(
                    .init(debugDescription: "This device is not eligible."))
        }
        try begin()
        defer { finish() }
        let before = lock.withLock { state.transcript.entries.count }
        let used = tools + now.tools
        let asked = Transcript.Prompt(
            metadata: metadata, segments: segments(of: prompt.pieces), options: now.options ?? options,
            responseFormat: schema.map { Transcript.ResponseFormat(schema: $0) }, contextOptions: context)
        await changeParts(to: now.lifecycles)
        await now.profile?.prompted(asked)
        record(.prompt(asked))
        do {
            var answer = try await converse(
                model, asked, tools: used, turn: now, schema: schema, context: context, partial: partial)
            answer.entries = lock.withLock { Array(state.transcript.entries.dropFirst(before + 1)) }
            count(answer.usage)
            return answer
        } catch {
            let policy = now.profile?.errorPolicy ?? lock.withLock { state.errorPolicy }
            if policy?.reverts ?? true {
                registrar.willSet(self, keyPath: \.transcript)
                lock.withLock { state.transcript.entries = Array(state.transcript.entries.prefix(before)) }
                registrar.didSet(self, keyPath: \.transcript)
            }
            throw error
        }
    }

    /// Tells the parts that joined since the last turn, and those that left.
    private nonisolated(nonsending) func changeParts(to lifecycles: [Lifecycle]) async {
        let earlier = lock.withLock {
            let earlier = state.lifecycles
            state.lifecycles = lifecycles
            return earlier
        }
        let before = Set(earlier.map { $0.name })
        let after = Set(lifecycles.map { $0.name })
        for part in lifecycles where part.appeared && !before.contains(part.name) {
            await part.action()
        }
        for part in earlier where !part.appeared && !after.contains(part.name) {
            await part.action()
        }
    }

    private nonisolated(nonsending) func converse(
        _ model: any LanguageModel, _ asked: Transcript.Prompt, tools: [any Tool], turn: SessionTurn,
        schema: GenerationSchema?, context: ContextOptions, partial: (@Sendable (SessionAnswer) -> Void)?
    ) async throws -> SessionAnswer {
        var total = Usage.none
        for _ in 0..<toolRounds {
            var history = lock.withLock { state.transcript }
            if let added = turn.instructions?.pieces, !added.isEmpty || !turn.tools.isEmpty {
                let entry = Transcript.Instructions(
                    segments: segments(of: added),
                    toolDefinitions: tools.map { Transcript.ToolDefinition(tool: $0) })
                history.entries.removeAll { entry in
                    if case .instructions = entry { return true }
                    return false
                }
                history.entries.insert(.instructions(entry), at: 0)
            }
            if let transform = turn.profile?.historyTransform {
                history.entries = transform(history.entries)
            }
            let offered = asked.options.toolCallingMode == .disallowed ? [] : tools
            let request = LanguageModelExecutorGenerationRequest(
                id: UUID(), transcript: history,
                enabledTools: offered.map { Transcript.ToolDefinition(tool: $0) }, schema: schema,
                generationOptions: asked.options, contextOptions: context, metadata: asked.metadata)
            let round = try await generate(model, request, schema: schema, partial: partial)
            total = total.adding(round.usage)
            for entry in round.entries {
                record(entry)
                if case .reasoning(let reasoning) = entry { await turn.profile?.reasoned(reasoning) }
                if case .data(let data) = entry { await turn.profile?.gotData(data) }
            }
            if !round.calls.isEmpty {
                for call in round.calls {
                    await turn.profile?.called(call)
                    let output = try await SessionPropertyValues.$current.withValue(values) {
                        try await perform(call, tools)
                    }
                    record(.toolOutput(output))
                    await turn.profile?.gave(call, output)
                }
                continue
            }
            let content: GeneratedContent
            if schema == nil {
                content = GeneratedContent(kind: .string(round.text))
            } else {
                do {
                    content = try GeneratedContent(json: round.text)
                } catch {
                    throw GenerationError.decodingFailure(
                        .init(debugDescription: "The model's answer is not the asked JSON."))
                }
            }
            if let response = round.response {
                await turn.profile?.answered(response)
            }
            return SessionAnswer(content: content, entries: [], usage: total)
        }
        throw GenerationError.exceededContextWindowSize(
            .init(debugDescription: "The model kept calling tools without answering."))
    }

    private nonisolated(nonsending) func generate(
        _ model: any LanguageModel, _ request: LanguageModelExecutorGenerationRequest, schema: GenerationSchema?,
        partial: (@Sendable (SessionAnswer) -> Void)?
    ) async throws -> GenerationRound {
        let channel = LanguageModelExecutorGenerationChannel()
        func start<Model: LanguageModel>(_ model: Model) throws -> Task<Void, any Swift.Error> {
            let executor = try Model.Executor(configuration: model.executorConfiguration)
            return Task {
                defer { channel.finish() }
                try await executor.respond(to: request, model: model, streamingInto: channel)
            }
        }
        let work = try start(model)
        var round = GenerationRound()
        await withTaskCancellationHandler {
            while let event = await channel.receive() {
                if round.apply(event), let partial {
                    let content: GeneratedContent?
                    if schema == nil {
                        content = GeneratedContent(kind: .string(round.text))
                    } else {
                        content = try? GeneratedContent(json: round.text)
                    }
                    if let content {
                        partial(SessionAnswer(content: content, entries: [], usage: round.usage))
                    }
                }
            }
        } onCancel: {
            work.cancel()
            // A model that pays no heed to cancelling must not keep the session busy.
            channel.queue.end()
        }
        try Task.checkCancellation()
        try await work.value
        round.close()
        return round
    }

    private nonisolated(nonsending) func perform(
        _ call: Transcript.ToolCall, _ tools: [any Tool]
    ) async throws -> Transcript.ToolOutput {
        guard let tool = tools.first(where: { $0.name == call.toolName }) else {
            throw GenerationError.decodingFailure(
                .init(debugDescription: "The model called \(call.toolName), which is not a tool here."))
        }
        do {
            let output = try await callTool(tool, call.arguments)
            return Transcript.ToolOutput(id: call.id, toolName: call.toolName, segments: segments(of: output.pieces))
        } catch {
            throw ToolCallError(tool: tool, underlyingError: error)
        }
    }
}

extension LanguageModelSession: nonisolated Observable {}
extension LanguageModelSession: @unchecked Sendable {}

/// Carries a value that is handed over once into a closure.
struct UnsafeBox<Value>: @unchecked Sendable {
    let value: Value

    init(_ value: Value) {
        self.value = value
    }
}

/// Transcript segments for the pieces of a prompt.
func segments(of pieces: [PromptPiece]) -> [Transcript.Segment] {
    pieces.map { piece in
        switch piece {
        case .text(let text):
            .text(Transcript.TextSegment(content: text))
        case .content(let content):
            .structure(Transcript.StructuredSegment(source: "GeneratedContent", content: content))
        case .attachment(let attachment, let label):
            .attachment(Transcript.AttachmentSegment(content: attachment, label: label))
        }
    }
}

/// The words of a list of segments.
func text(of segments: [Transcript.Segment]) -> String {
    segments.map { segment in
        switch segment {
        case .text(let part): part.content
        case .structure(let part): part.content.jsonString
        case .attachment(let part): part.label ?? "attachment"
        }
    }.joined(separator: "\n")
}
