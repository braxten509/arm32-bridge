// A transcript written out and read back in the form an iPhone writes, so an app can keep a conversation.
//
// Used by apps that save and restore sessions.
// Uses Swift's coding containers and `JSONValue`.
//
// Main parts, in order: the written form of entries and segments, then writing and reading.

import Foundation
import UniformTypeIdentifiers

private struct WrittenStructure: Codable {
    var content: JSONValue
    var source: String
}

private struct WrittenSegment: Codable {
    var type: String
    var id: String
    var text: String?
    var structure: WrittenStructure?
    var label: String?
    var contentType: String?
    var data: Data?
    var metadata: JSONValue?
    var url: URL?
}

struct WrittenFunction: Codable {
    var name: String
    var description: String
    var parameters: GenerationSchema
}

private struct WrittenTool: Codable {
    var type: String
    var function: WrittenFunction
}

private struct WrittenCall: Codable {
    var id: String
    var name: String
    var arguments: String
    var metadata: [String: JSONValue]?
}

private struct WrittenOptions: Codable {
    var temperature: Double?
    var maximumResponseTokens: Int?
}

private struct WrittenContext: Codable {
    var includeSchemaInPrompt: Bool?
}

private struct WrittenEntry: Codable {
    var role: String
    var id: String
    var contents: [WrittenSegment]?
    var tools: [WrittenTool]?
    var toolCalls: [WrittenCall]?
    var toolCallID: String?
    var toolName: String?
    var assets: [String]?
    var metadata: [String: JSONValue]?
    var signature: Data?
    var contentType: String?
    var data: Data?
    var options: WrittenOptions?
    var contextOptions: WrittenContext?
    var responseFormat: GenerationSchema?
}

private struct WrittenEntries: Codable {
    var entries: [WrittenEntry]
}

private struct WrittenTranscript: Codable {
    var type: String
    var version: String
    var transcript: WrittenEntries
}

private func written(_ metadata: [String: GeneratedContent]) -> [String: JSONValue]? {
    metadata.isEmpty ? nil : metadata.mapValues { JSONValue($0) }
}

private func read(_ metadata: [String: JSONValue]?) -> [String: any ConvertibleToGeneratedContent] {
    var result: [String: any ConvertibleToGeneratedContent] = [:]
    for (key, value) in metadata ?? [:] {
        result[key] = value.content
    }
    return result
}

private func written(_ segment: Transcript.Segment) -> WrittenSegment {
    switch segment {
    case .text(let part):
        return WrittenSegment(type: "text", id: part.id, text: part.content)
    case .structure(let part):
        let structure = WrittenStructure(content: JSONValue(part.content), source: part.source)
        return WrittenSegment(type: "structure", id: part.id, structure: structure)
    case .attachment(let part):
        var made = WrittenSegment(type: "attachment", id: part.id, label: part.label)
        switch part.content {
        case .image(let image):
            made.url = image.url
        case .data(let attached):
            made.contentType = attached.contentType.identifier
            made.data = attached.content
            made.metadata = JSONValue(attached.metadata)
        }
        return made
    }
}

private func segment(_ part: WrittenSegment) -> Transcript.Segment? {
    switch part.type {
    case "text":
        return .text(Transcript.TextSegment(id: part.id, content: part.text ?? ""))
    case "structure":
        guard let structure = part.structure else { return nil }
        return .structure(
            Transcript.StructuredSegment(id: part.id, source: structure.source, content: structure.content.content))
    case "attachment":
        if let url = part.url {
            let image = Transcript.ImageAttachment(imageURL: url)
            return .attachment(Transcript.AttachmentSegment(id: part.id, content: .image(image), label: part.label))
        }
        guard let identifier = part.contentType, let type = UTType(identifier), let data = part.data else {
            return nil
        }
        let attached = Transcript.DataAttachment(
            contentType: type, content: data,
            metadata: part.metadata?.content ?? GeneratedContent(properties: [:]))
        return .attachment(Transcript.AttachmentSegment(id: part.id, content: .data(attached), label: part.label))
    default:
        return nil
    }
}

private func written(_ entry: Transcript.Entry) -> WrittenEntry {
    switch entry {
    case .instructions(let value):
        let tools = value.toolDefinitions.map {
            WrittenTool(
                type: "function",
                function: WrittenFunction(name: $0.name, description: $0.description, parameters: $0.parameters))
        }
        return WrittenEntry(
            role: "instructions", id: value.id, contents: value.segments.map { written($0) },
            tools: tools.isEmpty ? nil : tools)
    case .prompt(let value):
        var format: GenerationSchema?
        if let kind = value.responseFormat?.kind, case .schema(let schema) = kind {
            format = schema
        }
        return WrittenEntry(
            role: "user", id: value.id, contents: value.segments.map { written($0) },
            metadata: written(value.metadata),
            options: WrittenOptions(
                temperature: value.options.temperature,
                maximumResponseTokens: value.options.maximumResponseTokens),
            contextOptions: WrittenContext(includeSchemaInPrompt: value.contextOptions.includeSchemaInPrompt),
            responseFormat: format)
    case .toolCalls(let value):
        let calls = value.map {
            WrittenCall(
                id: $0.id, name: $0.toolName, arguments: $0.arguments.jsonString, metadata: written($0.metadata))
        }
        return WrittenEntry(role: "response", id: value.id, toolCalls: calls)
    case .toolOutput(let value):
        return WrittenEntry(
            role: "tool", id: value.id, contents: value.segments.map { written($0) }, toolCallID: value.id,
            toolName: value.toolName)
    case .response(let value):
        var metadata = value.metadata.mapValues { JSONValue($0) }
        if !value.assetIDs.isEmpty {
            metadata["assetIDs"] = JSONValue(GeneratedContent(value.assetIDs))
        }
        return WrittenEntry(
            role: "response", id: value.id, contents: value.segments.map { written($0) }, assets: value.assetIDs,
            metadata: metadata.isEmpty ? nil : metadata)
    case .reasoning(let value):
        return WrittenEntry(
            role: "reasoning", id: value.id, contents: value.segments.map { written($0) },
            metadata: written(value.metadata), signature: value.signature)
    case .data(let value):
        return WrittenEntry(
            role: "data", id: value.id, metadata: ["value": JSONValue(value.metadata)],
            contentType: value.contentType.identifier, data: value.content)
    }
}

private func entry(_ part: WrittenEntry) throws -> Transcript.Entry {
    let segments = (part.contents ?? []).compactMap { segment($0) }
    switch part.role {
    case "instructions":
        let tools = (part.tools ?? []).map {
            Transcript.ToolDefinition(
                name: $0.function.name, description: $0.function.description, parameters: $0.function.parameters)
        }
        return .instructions(Transcript.Instructions(id: part.id, segments: segments, toolDefinitions: tools))
    case "user":
        let options = GenerationOptions(
            temperature: part.options?.temperature, maximumResponseTokens: part.options?.maximumResponseTokens)
        return .prompt(
            Transcript.Prompt(
                id: part.id, metadata: read(part.metadata), segments: segments, options: options,
                responseFormat: part.responseFormat.map { Transcript.ResponseFormat(schema: $0) },
                contextOptions: ContextOptions(includeSchemaInPrompt: part.contextOptions?.includeSchemaInPrompt)))
    case "tool":
        return .toolOutput(Transcript.ToolOutput(id: part.id, toolName: part.toolName ?? "", segments: segments))
    case "response":
        if let written = part.toolCalls {
            let calls = try written.map { call in
                Transcript.ToolCall(
                    id: call.id, metadata: read(call.metadata), toolName: call.name,
                    arguments: try GeneratedContent(json: call.arguments))
            }
            return .toolCalls(Transcript.ToolCalls(id: part.id, calls))
        }
        var metadata = read(part.metadata)
        metadata["assetIDs"] = nil
        var response = Transcript.Response(id: part.id, metadata: metadata, segments: segments)
        response.assetIDs = part.assets ?? []
        return .response(response)
    case "reasoning":
        return .reasoning(
            Transcript.Reasoning(
                id: part.id, metadata: read(part.metadata), segments: segments, signature: part.signature))
    case "data":
        let type = part.contentType.flatMap { UTType($0) } ?? .data
        return .data(
            Transcript.DataEntry(
                id: part.id, contentType: type, content: part.data ?? Data(),
                metadata: part.metadata?["value"]?.content ?? GeneratedContent(properties: [:])))
    default:
        throw DecodingError.dataCorrupted(
            .init(codingPath: [], debugDescription: "Unknown transcript entry \(part.role)."))
    }
}

extension Transcript: Codable {
    public init(from decoder: any Decoder) throws {
        let whole = try WrittenTranscript(from: decoder)
        self.init(entries: try whole.transcript.entries.map { try entry($0) })
    }

    public func encode(to encoder: any Encoder) throws {
        let whole = WrittenTranscript(
            type: "FoundationModels.Transcript", version: "1.1",
            transcript: WrittenEntries(entries: entries.map { written($0) }))
        try whole.encode(to: encoder)
    }
}
