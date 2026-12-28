// Every way a session is asked for an answer that arrives piece by piece.
//
// Used by apps that show a model's words as they come.
// Uses the session's shared request calls.
//
// Main parts, in order: text, structured content and generable types, older forms first.

import Foundation

extension LanguageModelSession {
    public final func streamResponse(
        to prompt: Prompt,
        options: GenerationOptions = GenerationOptions()
    ) -> sending ResponseStream<String> {
        let stream: ResponseStream<String> = streamed(
            prompt, nil, options, ContextOptions(), [:])
        return UnsafeBox(stream).value
    }

    @_disfavoredOverload
    public final func streamResponse(
        to prompt: String,
        options: GenerationOptions = GenerationOptions()
    ) -> sending ResponseStream<String> {
        let stream: ResponseStream<String> = streamed(
            Prompt(prompt), nil, options, ContextOptions(), [:])
        return UnsafeBox(stream).value
    }

    public final func streamResponse(
        options: GenerationOptions = GenerationOptions(),
        @PromptBuilder prompt: () throws -> Prompt
    ) rethrows -> sending ResponseStream<String> {
        let made = try prompt()
        let stream: ResponseStream<String> = streamed(
            made, nil, options, ContextOptions(), [:])
        return UnsafeBox(stream).value
    }

    public final func streamResponse(
        to prompt: Prompt,
        schema: GenerationSchema,
        includeSchemaInPrompt: Bool = true,
        options: GenerationOptions = GenerationOptions()
    ) -> sending ResponseStream<GeneratedContent> {
        let stream: ResponseStream<GeneratedContent> = streamed(
            prompt, schema, options, ContextOptions(includeSchemaInPrompt: includeSchemaInPrompt), [:])
        return UnsafeBox(stream).value
    }

    @_disfavoredOverload
    public final func streamResponse(
        to prompt: String,
        schema: GenerationSchema,
        includeSchemaInPrompt: Bool = true,
        options: GenerationOptions = GenerationOptions()
    ) -> sending ResponseStream<GeneratedContent> {
        let stream: ResponseStream<GeneratedContent> = streamed(
            Prompt(prompt), schema, options, ContextOptions(includeSchemaInPrompt: includeSchemaInPrompt), [:])
        return UnsafeBox(stream).value
    }

    public final func streamResponse(
        schema: GenerationSchema,
        includeSchemaInPrompt: Bool = true,
        options: GenerationOptions = GenerationOptions(),
        @PromptBuilder prompt: () throws -> Prompt
    ) rethrows -> sending ResponseStream<GeneratedContent> {
        let made = try prompt()
        let stream: ResponseStream<GeneratedContent> = streamed(
            made, schema, options, ContextOptions(includeSchemaInPrompt: includeSchemaInPrompt), [:])
        return UnsafeBox(stream).value
    }

    public final func streamResponse<Content>(
        to prompt: Prompt,
        generating type: Content.Type = Content.self,
        includeSchemaInPrompt: Bool = true,
        options: GenerationOptions = GenerationOptions()
    ) -> sending ResponseStream<Content> where Content: Generable {
        let stream: ResponseStream<Content> = streamed(
            prompt, Self.schema(for: type), options, ContextOptions(includeSchemaInPrompt: includeSchemaInPrompt), [:])
        return UnsafeBox(stream).value
    }

    @_disfavoredOverload
    public final func streamResponse<Content>(
        to prompt: String,
        generating type: Content.Type = Content.self,
        includeSchemaInPrompt: Bool = true,
        options: GenerationOptions = GenerationOptions()
    ) -> sending ResponseStream<Content> where Content: Generable {
        let stream: ResponseStream<Content> = streamed(
            Prompt(prompt), Self.schema(for: type), options,
            ContextOptions(includeSchemaInPrompt: includeSchemaInPrompt), [:])
        return UnsafeBox(stream).value
    }

    public final func streamResponse<Content>(
        generating type: Content.Type = Content.self,
        includeSchemaInPrompt: Bool = true,
        options: GenerationOptions = GenerationOptions(),
        @PromptBuilder prompt: () throws -> Prompt
    ) rethrows -> sending ResponseStream<Content> where Content: Generable {
        let made = try prompt()
        let stream: ResponseStream<Content> = streamed(
            made, Self.schema(for: type), options, ContextOptions(includeSchemaInPrompt: includeSchemaInPrompt), [:])
        return UnsafeBox(stream).value
    }

    public final func streamResponse(
        to prompt: Prompt,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(),
        metadata: [String: any ConvertibleToGeneratedContent] = [:]
    ) -> sending ResponseStream<String> {
        let stream: ResponseStream<String> = streamed(
            prompt, nil, options, contextOptions, metadata)
        return UnsafeBox(stream).value
    }

    @_disfavoredOverload
    public final func streamResponse(
        to prompt: String,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(),
        metadata: [String: any ConvertibleToGeneratedContent] = [:]
    ) -> sending ResponseStream<String> {
        let stream: ResponseStream<String> = streamed(
            Prompt(prompt), nil, options, contextOptions, metadata)
        return UnsafeBox(stream).value
    }

    public final func streamResponse(
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(),
        metadata: [String: any ConvertibleToGeneratedContent] = [:],
        @PromptBuilder prompt: () throws -> Prompt
    ) rethrows -> sending ResponseStream<String> {
        let made = try prompt()
        let stream: ResponseStream<String> = streamed(
            made, nil, options, contextOptions, metadata)
        return UnsafeBox(stream).value
    }

    @_disfavoredOverload
    public final func streamResponse(
        to prompt: Prompt,
        schema: GenerationSchema,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(includeSchemaInPrompt: true),
        metadata: [String: any ConvertibleToGeneratedContent] = [:]
    ) -> sending ResponseStream<GeneratedContent> {
        let stream: ResponseStream<GeneratedContent> = streamed(
            prompt, schema, options, contextOptions, metadata)
        return UnsafeBox(stream).value
    }

    @_disfavoredOverload
    public final func streamResponse(
        to prompt: String,
        schema: GenerationSchema,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(includeSchemaInPrompt: true),
        metadata: [String: any ConvertibleToGeneratedContent] = [:]
    ) -> sending ResponseStream<GeneratedContent> {
        let stream: ResponseStream<GeneratedContent> = streamed(
            Prompt(prompt), schema, options, contextOptions, metadata)
        return UnsafeBox(stream).value
    }

    @_disfavoredOverload
    public final func streamResponse(
        schema: GenerationSchema,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(includeSchemaInPrompt: true),
        metadata: [String: any ConvertibleToGeneratedContent] = [:],
        @PromptBuilder prompt: () throws -> Prompt
    ) rethrows -> sending ResponseStream<GeneratedContent> {
        let made = try prompt()
        let stream: ResponseStream<GeneratedContent> = streamed(
            made, schema, options, contextOptions, metadata)
        return UnsafeBox(stream).value
    }

    public final func streamResponse<Content>(
        to prompt: Prompt,
        generating type: Content.Type = Content.self,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(includeSchemaInPrompt: true),
        metadata: [String: any ConvertibleToGeneratedContent] = [:]
    ) -> sending ResponseStream<Content> where Content: Generable {
        let stream: ResponseStream<Content> = streamed(
            prompt, Self.schema(for: type), options, contextOptions, metadata)
        return UnsafeBox(stream).value
    }

    @_disfavoredOverload
    public final func streamResponse<Content>(
        to prompt: String,
        generating type: Content.Type = Content.self,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(includeSchemaInPrompt: true),
        metadata: [String: any ConvertibleToGeneratedContent] = [:]
    ) -> sending ResponseStream<Content> where Content: Generable {
        let stream: ResponseStream<Content> = streamed(
            Prompt(prompt), Self.schema(for: type), options, contextOptions, metadata)
        return UnsafeBox(stream).value
    }

    public final func streamResponse<Content>(
        generating type: Content.Type = Content.self,
        options: GenerationOptions = GenerationOptions(),
        contextOptions: ContextOptions = ContextOptions(includeSchemaInPrompt: true),
        metadata: [String: any ConvertibleToGeneratedContent] = [:],
        @PromptBuilder prompt: () throws -> Prompt
    ) rethrows -> sending ResponseStream<Content> where Content: Generable {
        let made = try prompt()
        let stream: ResponseStream<Content> = streamed(
            made, Self.schema(for: type), options, contextOptions, metadata)
        return UnsafeBox(stream).value
    }
}
