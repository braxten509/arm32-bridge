// Every way a session is asked for an answer, whole or streamed.
//
// Used by apps that ask a model for text, structured content or a generable type.
// Uses the session's request loop and response streams.
//
// Main parts, in order: the shared calls, whole answers, then streamed answers.

import Foundation

extension LanguageModelSession {
    nonisolated(nonsending) func whole<Content: Generable>(
        _ prompt: Prompt, _ schema: GenerationSchema?, _ options: GenerationOptions, _ context: ContextOptions,
        _ metadata: [String: any ConvertibleToGeneratedContent]
    ) async throws -> Response<Content> {
        let answer = try await run(
            prompt, schema: schema, options: options, context: context, metadata: metadata, partial: nil)
        return try Response<Content>(answer: answer)
    }

    func streamed<Content: Generable>(
        _ prompt: Prompt, _ schema: GenerationSchema?, _ options: GenerationOptions, _ context: ContextOptions,
        _ metadata: [String: any ConvertibleToGeneratedContent]
    ) -> ResponseStream<Content> {
        let values = UnsafeBox(metadata.mapValues { $0.generatedContent })
        return ResponseStream<Content>(source: { partial in
            try await self.run(
                prompt, schema: schema, options: options, context: context, metadata: values.value, partial: partial)
        })
    }

    /// The schema a type is asked with; words need none.
    static func schema<Content: Generable>(for type: Content.Type) -> GenerationSchema? {
        type == String.self ? nil : type.generationSchema
    }

    @discardableResult
    public nonisolated(nonsending) final func respond(
        to prompt: Prompt,
        options: GenerationOptions = GenerationOptions()
    ) async throws -> Response<String> {
        try await whole(
            prompt, nil, options, ContextOptions(), [:])
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond(
        to prompt: String,
        options: GenerationOptions = GenerationOptions()
    ) async throws -> Response<String> {
        try await whole(
            Prompt(prompt), nil, options, ContextOptions(), [:])
    }

    @discardableResult
    public nonisolated(nonsending) final func respond(
        options: GenerationOptions = GenerationOptions(),
        @PromptBuilder prompt: () throws -> Prompt
    ) async throws -> Response<String> {
        let made = try prompt()
        return try await whole(
            made, nil, options, ContextOptions(), [:])
    }

    @discardableResult
    public nonisolated(nonsending) final func respond(
        to prompt: Prompt,
        schema: GenerationSchema,
        includeSchemaInPrompt: Bool = true,
        options: GenerationOptions = GenerationOptions()
    ) async throws -> Response<GeneratedContent> {
        try await whole(
            prompt, schema, options, ContextOptions(includeSchemaInPrompt: includeSchemaInPrompt), [:])
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond(
        to prompt: String,
        schema: GenerationSchema,
        includeSchemaInPrompt: Bool = true,
        options: GenerationOptions = GenerationOptions()
    ) async throws -> Response<GeneratedContent> {
        try await whole(
            Prompt(prompt), schema, options, ContextOptions(includeSchemaInPrompt: includeSchemaInPrompt), [:])
    }

    @discardableResult
    public nonisolated(nonsending) final func respond(
        schema: GenerationSchema,
        includeSchemaInPrompt: Bool = true,
        options: GenerationOptions = GenerationOptions(),
        @PromptBuilder prompt: () throws -> Prompt
    ) async throws -> Response<GeneratedContent> {
        let made = try prompt()
        return try await whole(
            made, schema, options, ContextOptions(includeSchemaInPrompt: includeSchemaInPrompt), [:])
    }

    @discardableResult
    public nonisolated(nonsending) final func respond<Content>(
        to prompt: Prompt,
        generating type: Content.Type = Content.self,
        includeSchemaInPrompt: Bool = true,
        options: GenerationOptions = GenerationOptions()
    ) async throws -> Response<Content> where Content: Generable {
        try await whole(
            prompt, Self.schema(for: type), options, ContextOptions(includeSchemaInPrompt: includeSchemaInPrompt), [:])
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond<Content>(
        to prompt: String,
        generating type: Content.Type = Content.self,
        includeSchemaInPrompt: Bool = true,
        options: GenerationOptions = GenerationOptions()
    ) async throws -> Response<Content> where Content: Generable {
        try await whole(
            Prompt(prompt), Self.schema(for: type), options,
            ContextOptions(includeSchemaInPrompt: includeSchemaInPrompt), [:])
    }

    @discardableResult
    public nonisolated(nonsending) final func respond<Content>(
        generating type: Content.Type = Content.self,
        includeSchemaInPrompt: Bool = true,
        options: GenerationOptions = GenerationOptions(),
        @PromptBuilder prompt: () throws -> Prompt
    ) async throws -> Response<Content> where Content: Generable {
        let made = try prompt()
        return try await whole(
            made, Self.schema(for: type), options, ContextOptions(includeSchemaInPrompt: includeSchemaInPrompt), [:])
    }

    @discardableResult
    public nonisolated(nonsending) final func respond(
        to prompt: Prompt,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(),
        metadata: [String: any ConvertibleToGeneratedContent] = [:]
    ) async throws -> Response<String> {
        try await whole(
            prompt, nil, options, contextOptions, metadata)
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond(
        to prompt: String,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(),
        metadata: [String: any ConvertibleToGeneratedContent] = [:]
    ) async throws -> Response<String> {
        try await whole(
            Prompt(prompt), nil, options, contextOptions, metadata)
    }

    @discardableResult
    public nonisolated(nonsending) final func respond(
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(),
        metadata: [String: any ConvertibleToGeneratedContent] = [:],
        @PromptBuilder prompt: () throws -> Prompt
    ) async throws -> Response<String> {
        let made = try prompt()
        return try await whole(
            made, nil, options, contextOptions, metadata)
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond(
        to prompt: Prompt,
        schema: GenerationSchema,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(includeSchemaInPrompt: true),
        metadata: [String: any ConvertibleToGeneratedContent] = [:]
    ) async throws -> Response<GeneratedContent> {
        try await whole(
            prompt, schema, options, contextOptions, metadata)
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond(
        to prompt: String,
        schema: GenerationSchema,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(includeSchemaInPrompt: true),
        metadata: [String: any ConvertibleToGeneratedContent] = [:]
    ) async throws -> Response<GeneratedContent> {
        try await whole(
            Prompt(prompt), schema, options, contextOptions, metadata)
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond(
        schema: GenerationSchema,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(includeSchemaInPrompt: true),
        metadata: [String: any ConvertibleToGeneratedContent] = [:],
        @PromptBuilder prompt: () throws -> Prompt
    ) async throws -> Response<GeneratedContent> {
        let made = try prompt()
        return try await whole(
            made, schema, options, contextOptions, metadata)
    }

    @discardableResult
    public nonisolated(nonsending) final func respond<Content>(
        to prompt: Prompt,
        generating type: Content.Type = Content.self,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(includeSchemaInPrompt: true),
        metadata: [String: any ConvertibleToGeneratedContent] = [:]
    ) async throws -> Response<Content> where Content: Generable {
        try await whole(
            prompt, Self.schema(for: type), options, contextOptions, metadata)
    }

    @discardableResult
    @_disfavoredOverload
    public nonisolated(nonsending) final func respond<Content>(
        to prompt: String,
        generating type: Content.Type = Content.self,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(includeSchemaInPrompt: true),
        metadata: [String: any ConvertibleToGeneratedContent] = [:]
    ) async throws -> Response<Content> where Content: Generable {
        try await whole(
            Prompt(prompt), Self.schema(for: type), options, contextOptions, metadata)
    }

    @discardableResult
    public nonisolated(nonsending) final func respond<Content>(
        generating type: Content.Type = Content.self,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(includeSchemaInPrompt: true),
        metadata: [String: any ConvertibleToGeneratedContent] = [:],
        @PromptBuilder prompt: () throws -> Prompt
    ) async throws -> Response<Content> where Content: Generable {
        let made = try prompt()
        return try await whole(
            made, Self.schema(for: type), options, contextOptions, metadata)
    }
}
