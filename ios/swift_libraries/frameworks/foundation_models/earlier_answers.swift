// The forms programs built with earlier releases ask for, which today's source no longer shows.
//
// Used by such programs; each hands on to the form of today.
// Uses the session, its requests, its transcript and the channel of a custom model.
//
// Main parts, in order: metadata of any Codable values, answers, streams, sessions, entries, the channel,
// then descriptions for finding faults.

import Foundation

/// Metadata given as any Codable values, as the content today's forms take.
func contentValues(
    _ metadata: [String: any Codable & Equatable & Sendable]
) -> [String: any ConvertibleToGeneratedContent] {
    metadata.mapValues { value -> any ConvertibleToGeneratedContent in
        let written = (try? JSONEncoder().encode(value)).map { String(decoding: $0, as: UTF8.self) }
        return written.flatMap { try? GeneratedContent(json: $0) } ?? GeneratedContent(kind: .null)
    }
}

extension LanguageModelSession {
    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond<Content: Generable>(
        to prompt: Prompt, generating type: Content.Type, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable]
    ) async throws -> Response<Content> {
        try await respond(
            to: prompt, generating: type, options: options, contextOptions: contextOptions,
            metadata: contentValues(metadata))
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond<Content: Generable>(
        to prompt: String, generating type: Content.Type, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable]
    ) async throws -> Response<Content> {
        try await respond(
            to: prompt, generating: type, options: options, contextOptions: contextOptions,
            metadata: contentValues(metadata))
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond<Content: Generable>(
        generating type: Content.Type, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable],
        @PromptBuilder prompt: () throws -> Prompt
    ) async throws -> Response<Content> {
        try await respond(
            generating: type, options: options, contextOptions: contextOptions, metadata: contentValues(metadata),
            prompt: prompt)
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond(
        to prompt: Prompt, schema: GenerationSchema, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable]
    ) async throws -> Response<GeneratedContent> {
        try await respond(
            to: prompt, schema: schema, options: options, contextOptions: contextOptions,
            metadata: contentValues(metadata))
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond(
        to prompt: String, schema: GenerationSchema, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable]
    ) async throws -> Response<GeneratedContent> {
        try await respond(
            to: prompt, schema: schema, options: options, contextOptions: contextOptions,
            metadata: contentValues(metadata))
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond(
        schema: GenerationSchema, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable],
        @PromptBuilder prompt: () throws -> Prompt
    ) async throws -> Response<GeneratedContent> {
        try await respond(
            schema: schema, options: options, contextOptions: contextOptions, metadata: contentValues(metadata),
            prompt: prompt)
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond(
        to prompt: Prompt, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable]
    ) async throws -> Response<String> {
        try await respond(
            to: prompt, options: options, contextOptions: contextOptions, metadata: contentValues(metadata))
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond(
        to prompt: String, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable]
    ) async throws -> Response<String> {
        try await respond(
            to: prompt, options: options, contextOptions: contextOptions, metadata: contentValues(metadata))
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond(
        options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable],
        @PromptBuilder prompt: () throws -> Prompt
    ) async throws -> Response<String> {
        try await respond(
            options: options, contextOptions: contextOptions, metadata: contentValues(metadata), prompt: prompt)
    }
}

extension LanguageModelSession {
    @_disfavoredOverload
    public final func streamResponse<Content: Generable>(
        to prompt: Prompt, generating type: Content.Type, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable]
    ) -> ResponseStream<Content> {
        streamResponse(
            to: prompt, generating: type, options: options, contextOptions: contextOptions,
            metadata: contentValues(metadata))
    }

    @_disfavoredOverload
    public final func streamResponse<Content: Generable>(
        to prompt: String, generating type: Content.Type, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable]
    ) -> ResponseStream<Content> {
        streamResponse(
            to: prompt, generating: type, options: options, contextOptions: contextOptions,
            metadata: contentValues(metadata))
    }

    @_disfavoredOverload
    public final func streamResponse<Content: Generable>(
        generating type: Content.Type, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable],
        @PromptBuilder prompt: () throws -> Prompt
    ) throws -> ResponseStream<Content> {
        try streamResponse(
            generating: type, options: options, contextOptions: contextOptions, metadata: contentValues(metadata),
            prompt: prompt)
    }

    @_disfavoredOverload
    public final func streamResponse(
        to prompt: Prompt, schema: GenerationSchema, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable]
    ) -> ResponseStream<GeneratedContent> {
        streamResponse(
            to: prompt, schema: schema, options: options, contextOptions: contextOptions,
            metadata: contentValues(metadata))
    }

    @_disfavoredOverload
    public final func streamResponse(
        to prompt: String, schema: GenerationSchema, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable]
    ) -> ResponseStream<GeneratedContent> {
        streamResponse(
            to: prompt, schema: schema, options: options, contextOptions: contextOptions,
            metadata: contentValues(metadata))
    }

    @_disfavoredOverload
    public final func streamResponse(
        schema: GenerationSchema, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable],
        @PromptBuilder prompt: () throws -> Prompt
    ) throws -> ResponseStream<GeneratedContent> {
        try streamResponse(
            schema: schema, options: options, contextOptions: contextOptions, metadata: contentValues(metadata),
            prompt: prompt)
    }

    @_disfavoredOverload
    public final func streamResponse(
        to prompt: Prompt, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable]
    ) -> ResponseStream<String> {
        streamResponse(
            to: prompt, options: options, contextOptions: contextOptions, metadata: contentValues(metadata))
    }

    @_disfavoredOverload
    public final func streamResponse(
        to prompt: String, options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable]
    ) -> ResponseStream<String> {
        streamResponse(
            to: prompt, options: options, contextOptions: contextOptions, metadata: contentValues(metadata))
    }

    @_disfavoredOverload
    public final func streamResponse(
        options: GenerationOptions, contextOptions: ContextOptions,
        metadata: [String: any Codable & Equatable & Sendable],
        @PromptBuilder prompt: () throws -> Prompt
    ) throws -> ResponseStream<String> {
        try streamResponse(
            options: options, contextOptions: contextOptions, metadata: contentValues(metadata), prompt: prompt)
    }
}
