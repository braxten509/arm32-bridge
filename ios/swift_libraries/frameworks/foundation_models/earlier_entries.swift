// Sessions, entries and prompts made in the forms programs built with earlier releases ask for.
//
// Used by such programs; each hands on to the form of today.
// Uses `contentValues` of earlier_answers.swift.
//
// Main parts, in order: sessions of the two system models, transcript entries, then prompts and instructions.

import Foundation

extension LanguageModelSession {
    public convenience init(model: PrivateCloudComputeLanguageModel, tools: [any Tool], transcript: Transcript) {
        self.init(model: model as any LanguageModel, tools: tools, transcript: transcript)
    }

    public convenience init(model: PrivateCloudComputeLanguageModel, tools: [any Tool], instructions: Instructions?) {
        self.init(model: model as any LanguageModel, tools: tools, transcript: Self.opening(instructions, tools))
    }

    public convenience init(model: PrivateCloudComputeLanguageModel, tools: [any Tool], instructions: String?) {
        self.init(model: model, tools: tools, instructions: instructions.map { Instructions($0) })
    }

    public convenience init(
        model: PrivateCloudComputeLanguageModel, tools: [any Tool],
        @InstructionsBuilder instructions: () throws -> Instructions
    ) throws {
        let made = try instructions()
        self.init(model: model, tools: tools, instructions: Optional(made))
    }

    public convenience init(model: SystemLanguageModel, dynamicInstructions: __owned some DynamicInstructions) {
        self.init(model: model, dynamicInstructions: dynamicInstructions, history: [Transcript.Entry]())
    }

    public convenience init(model: PrivateCloudComputeLanguageModel,
    dynamicInstructions: __owned some DynamicInstructions) {
        self.init(model: model, dynamicInstructions: dynamicInstructions, history: [Transcript.Entry]())
    }

    public convenience init(model: some LanguageModel, transcriptWithTools: Transcript) {
        self.init(model: model as any LanguageModel, tools: [], transcript: transcriptWithTools)
    }
}

extension Transcript.Prompt {
    @_disfavoredOverload
    public init(
        id: String, metadata: [String: any Codable & Equatable & Sendable], segments: [Transcript.Segment],
        options: GenerationOptions,
        responseFormat: Transcript.ResponseFormat?, contextOptions: ContextOptions
    ) {
        self.init(
            id: id, metadata: contentValues(metadata), segments: segments, options: options,
            responseFormat: responseFormat, contextOptions: contextOptions)
    }

    public init(
        id: String, segments: [Transcript.Segment], options: GenerationOptions,
        responseFormat: Transcript.ResponseFormat?, contextOptions: ContextOptions
    ) {
        let none: [String: any ConvertibleToGeneratedContent] = [:]
        self.init(
            id: id, metadata: none, segments: segments, options: options, responseFormat: responseFormat,
            contextOptions: contextOptions)
    }
}

extension Transcript.Response {
    @_disfavoredOverload
    public init(id: String, metadata: [String: any Codable & Equatable & Sendable], segments: [Transcript.Segment]) {
        self.init(id: id, metadata: contentValues(metadata), segments: segments)
    }
}

extension Transcript.Reasoning {
    @_disfavoredOverload
    public init(id: String, metadata: [String: any Codable & Equatable & Sendable], segments: [Transcript.Segment],
    signature: Data?) {
        self.init(id: id, metadata: contentValues(metadata), segments: segments, signature: signature)
    }
}

extension Transcript.ToolCall {
    @_disfavoredOverload
    public init(id: String, metadata: [String: any Codable & Equatable & Sendable], toolName: String,
    arguments: GeneratedContent) {
        self.init(id: id, metadata: contentValues(metadata), toolName: toolName, arguments: arguments)
    }

    /// A call whose arguments are still the text the model wrote.
    public init(id: String, metadata: [String: any ConvertibleToGeneratedContent], toolName: String,
    rawArguments: String) throws {
        let arguments = try GeneratedContent(json: rawArguments)
        self.init(id: id, metadata: metadata, toolName: toolName, arguments: arguments)
    }
}

extension Transcript.Entry {
    public init(instructions: some InstructionsRepresentable, tools: [any Tool]) {
        self = .instructions(Transcript.Instructions(
            segments: segments(of: instructions.instructionsRepresentation.pieces),
            toolDefinitions: tools.map { Transcript.ToolDefinition(tool: $0) }))
    }

    public init<Failure: Swift.Error>(
        @InstructionsBuilder instructions: () throws(Failure) -> FoundationModels.Instructions, tools: [any Tool]
    ) throws(Failure) {
        let made = try instructions()
        self.init(instructions: made, tools: tools)
    }

    public init(prompt: some PromptRepresentable) {
        let pieces = prompt.promptRepresentation.pieces
        self = .prompt(Transcript.Prompt(segments: segments(of: pieces)))
    }

    public init<Failure: Swift.Error>(
        @PromptBuilder prompt: () throws(Failure) -> FoundationModels.Prompt
    ) throws(Failure) {
        let made = try prompt()
        self.init(prompt: made)
    }

    public var instructions: Transcript.Instructions? {
        if case .instructions(let held) = self { return held }
        return nil
    }

    public var response: Transcript.Response? {
        if case .response(let held) = self { return held }
        return nil
    }

    public var toolCalls: Transcript.ToolCalls? {
        if case .toolCalls(let held) = self { return held }
        return nil
    }

    public var toolOutput: Transcript.ToolOutput? {
        if case .toolOutput(let held) = self { return held }
        return nil
    }
}

extension Prompt: ExpressibleByStringLiteral {
    public init(stringLiteral value: String) {
        self.init(pieces: [.text(value)])
    }
}

extension Prompt {
    /// The content itself; an error met while it was built has already been thrown by then.
    public init(content: some PromptRepresentable, error: (any Swift.Error)?) {
        self.init(content)
    }
}

extension Instructions: ExpressibleByStringLiteral {
    public init(stringLiteral value: String) {
        self.init(pieces: [.text(value)])
    }
}

extension Instructions {
    /// The content itself; an error met while it was built has already been thrown by then.
    public init(content: some InstructionsRepresentable, error: (any Swift.Error)?) {
        self.init(content)
    }
}

extension Prompt {
    public init(_ prompts: [Prompt]) {
        self.init(pieces: prompts.flatMap { $0.pieces })
    }
}
