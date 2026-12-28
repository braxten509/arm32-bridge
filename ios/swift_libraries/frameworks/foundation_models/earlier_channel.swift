// The channel of a custom model with metadata as programs built with earlier releases give it.
//
// Used by such models; each hands on to the form of today.
// Uses `contentValues` of earlier_answers.swift.
//
// Main parts, in order: token counts, the metadata and usage of each kind of event, then error descriptions.

import Foundation

extension LanguageModelExecutorGenerationChannel.Usage {
    @_disfavoredOverload
    public init(
        input: Input, output: Output, metadata: [String: any Codable & Equatable & Sendable]
    ) {
        self.init(input: input, output: output, metadata: contentValues(metadata))
    }
}

extension LanguageModelSession.Usage {
    @_disfavoredOverload
    public init(
        input: Input, output: Output, metadata: [String: any Codable & Equatable & Sendable]
    ) {
        self.init(input: input, output: output, metadata: contentValues(metadata))
    }
}

extension LanguageModelExecutorGenerationChannel.Response.Action {
    @_disfavoredOverload
    public static func updateMetadata(_ values: [String: any Codable & Equatable & Sendable])
        -> LanguageModelExecutorGenerationChannel.Response.Action {
        updateMetadata(contentValues(values))
    }

    @_disfavoredOverload
    public static func updateUsage(
        input: LanguageModelExecutorGenerationChannel.Usage.Input,
        output: LanguageModelExecutorGenerationChannel.Usage.Output,
        metadata: [String: any Codable & Equatable & Sendable]
    ) -> LanguageModelExecutorGenerationChannel.Response.Action {
        updateUsage(input: input, output: output, metadata: contentValues(metadata))
    }
}

extension LanguageModelExecutorGenerationChannel.Reasoning.Action {
    @_disfavoredOverload
    public static func updateMetadata(_ values: [String: any Codable & Equatable & Sendable])
        -> LanguageModelExecutorGenerationChannel.Reasoning.Action {
        updateMetadata(contentValues(values))
    }

    @_disfavoredOverload
    public static func updateUsage(
        input: LanguageModelExecutorGenerationChannel.Usage.Input,
        output: LanguageModelExecutorGenerationChannel.Usage.Output,
        metadata: [String: any Codable & Equatable & Sendable]
    ) -> LanguageModelExecutorGenerationChannel.Reasoning.Action {
        updateUsage(input: input, output: output, metadata: contentValues(metadata))
    }
}

extension LanguageModelExecutorGenerationChannel.ToolCalls.Action {
    @_disfavoredOverload
    public static func updateMetadata(_ values: [String: any Codable & Equatable & Sendable])
        -> LanguageModelExecutorGenerationChannel.ToolCalls.Action {
        updateMetadata(contentValues(values))
    }

    @_disfavoredOverload
    public static func updateUsage(
        input: LanguageModelExecutorGenerationChannel.Usage.Input,
        output: LanguageModelExecutorGenerationChannel.Usage.Output,
        metadata: [String: any Codable & Equatable & Sendable]
    ) -> LanguageModelExecutorGenerationChannel.ToolCalls.Action {
        updateUsage(input: input, output: output, metadata: contentValues(metadata))
    }
}

extension LanguageModelExecutorGenerationChannel.ToolCalls.ToolCall.Action {
    @_disfavoredOverload
    public static func updateMetadata(_ values: [String: any Codable & Equatable & Sendable])
        -> LanguageModelExecutorGenerationChannel.ToolCalls.ToolCall.Action {
        updateMetadata(contentValues(values))
    }
}

extension GeneratedContent.ParsingError: CustomDebugStringConvertible {}

extension LanguageModelSession.GenerationError: CustomDebugStringConvertible {
    public var debugDescription: String {
        switch self {
        case .exceededContextWindowSize(let context), .assetsUnavailable(let context),
            .guardrailViolation(let context), .unsupportedGuide(let context),
            .unsupportedLanguageOrLocale(let context), .decodingFailure(let context), .rateLimited(let context),
            .concurrentRequests(let context), .refusal(_, let context):
            context.debugDescription
        }
    }
}
