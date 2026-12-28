// The entries of a transcript and the segments inside them.
//
// Used by transcripts and sessions.
// Uses generated content, generation options and schemas.
//
// Main parts, in order: instructions, tools, prompt, response format, tool calls, answers, segments.

import Foundation
import UniformTypeIdentifiers

extension Transcript {
    public struct Instructions: Sendable, Identifiable, Equatable {
        public typealias ID = String

        public var id: String
        public var segments: [Transcript.Segment]
        public var toolDefinitions: [Transcript.ToolDefinition]

        public init(
            id: String = UUID().uuidString, segments: [Transcript.Segment],
            toolDefinitions: [Transcript.ToolDefinition]
        ) {
            self.id = id
            self.segments = segments
            self.toolDefinitions = toolDefinitions
        }

        public static func == (a: Instructions, b: Instructions) -> Bool {
            a.id == b.id && a.segments == b.segments && a.toolDefinitions == b.toolDefinitions
        }
    }

    public struct ToolDefinition: Sendable, Equatable {
        public var name: String
        public var description: String
        private var stored: GenerationSchema

        public var parameters: GenerationSchema {
            get { stored }
            set { stored = newValue }
        }

        public init(name: String, description: String, parameters: GenerationSchema) {
            self.name = name
            self.description = description
            stored = parameters
        }

        public init(tool: some Tool) {
            self.init(name: tool.name, description: tool.description, parameters: tool.parameters)
        }

        public static func == (lhs: ToolDefinition, rhs: ToolDefinition) -> Bool {
            lhs.name == rhs.name && lhs.description == rhs.description
                && lhs.parameters.debugDescription == rhs.parameters.debugDescription
        }
    }

    public struct Prompt: Sendable, Identifiable, Equatable {
        public typealias ID = String

        public var id: String
        public var segments: [Transcript.Segment]
        public var options: GenerationOptions
        public var contextOptions: ContextOptions
        public var metadata: [String: GeneratedContent]
        public var responseFormat: Transcript.ResponseFormat?

        public init(
            id: String = UUID().uuidString, metadata: [String: any ConvertibleToGeneratedContent] = [:],
            segments: [Transcript.Segment], options: GenerationOptions = GenerationOptions(),
            responseFormat: Transcript.ResponseFormat? = nil, contextOptions: ContextOptions = ContextOptions()
        ) {
            self.id = id
            self.metadata = metadata.mapValues { $0.generatedContent }
            self.segments = segments
            self.options = options
            self.responseFormat = responseFormat
            self.contextOptions = contextOptions
        }

        public init(
            id: String = UUID().uuidString, segments: [Transcript.Segment],
            options: GenerationOptions = GenerationOptions(), responseFormat: Transcript.ResponseFormat? = nil
        ) {
            self.init(
                id: id, metadata: [:], segments: segments, options: options, responseFormat: responseFormat,
                contextOptions: ContextOptions())
        }

        public static func == (a: Prompt, b: Prompt) -> Bool {
            a.id == b.id && a.segments == b.segments && a.options == b.options
                && a.responseFormat == b.responseFormat && a.contextOptions == b.contextOptions
                && a.metadata == b.metadata
        }
    }

    public struct ResponseFormat: Sendable, Equatable {
        public enum Kind: Sendable {
            case schema(GenerationSchema)
        }

        public let kind: Kind
        private let title: String

        public var name: String {
            title
        }

        public init<Content>(type: Content.Type) where Content: Generable {
            kind = .schema(Content.generationSchema)
            title = schemaName(of: type)
        }

        public init(schema: GenerationSchema) {
            kind = .schema(schema)
            title = schema.name
        }

        public static func == (a: ResponseFormat, b: ResponseFormat) -> Bool {
            a.kind == b.kind
        }
    }

    public struct ToolCalls: Sendable, Identifiable, Equatable {
        public typealias ID = String

        public var id: String
        var calls: [Transcript.ToolCall]

        public init<S>(id: String = UUID().uuidString, _ calls: S) where S: Sequence, S.Element == Transcript.ToolCall {
            self.id = id
            self.calls = Array(calls)
        }

        public static func == (a: ToolCalls, b: ToolCalls) -> Bool {
            a.id == b.id && a.calls == b.calls
        }
    }

    public struct ToolCall: Sendable, Identifiable, Equatable {
        public typealias ID = String

        public var id: String
        public var toolName: String
        private var stored: GeneratedContent
        public var metadata: [String: GeneratedContent]

        public var arguments: GeneratedContent {
            get { stored }
            set { stored = newValue }
        }

        public init(id: String, toolName: String, arguments: GeneratedContent) {
            self.init(id: id, metadata: [:], toolName: toolName, arguments: arguments)
        }

        public init(
            id: String, metadata: [String: any ConvertibleToGeneratedContent], toolName: String,
            arguments: GeneratedContent
        ) {
            self.id = id
            self.toolName = toolName
            stored = arguments
            self.metadata = metadata.mapValues { $0.generatedContent }
        }

        public static func == (a: ToolCall, b: ToolCall) -> Bool {
            a.id == b.id && a.toolName == b.toolName && a.arguments == b.arguments && a.metadata == b.metadata
        }
    }

    public struct ToolOutput: Sendable, Identifiable, Equatable {
        public typealias ID = String

        public var id: String
        public var toolName: String
        public var segments: [Transcript.Segment]

        public init(id: String, toolName: String, segments: [Transcript.Segment]) {
            self.id = id
            self.toolName = toolName
            self.segments = segments
        }

        public static func == (a: ToolOutput, b: ToolOutput) -> Bool {
            a.id == b.id && a.toolName == b.toolName && a.segments == b.segments
        }
    }

    public struct Response: Sendable, Identifiable, Equatable {
        public typealias ID = String

        public var id: String
        public var assetIDs: [String]
        @usableFromInline
        internal var _metadata: [String: GeneratedContent]
        public var segments: [Transcript.Segment]

        public var metadata: [String: GeneratedContent] {
            _metadata
        }

        public init(id: String = UUID().uuidString, assetIDs: [String], segments: [Transcript.Segment]) {
            self.id = id
            self.assetIDs = assetIDs
            _metadata = [:]
            self.segments = segments
        }

        public init(
            id: String = UUID().uuidString, metadata: [String: any ConvertibleToGeneratedContent] = [:],
            segments: [Transcript.Segment]
        ) {
            self.id = id
            assetIDs = []
            _metadata = metadata.mapValues { $0.generatedContent }
            self.segments = segments
        }

        public static func == (a: Response, b: Response) -> Bool {
            a.id == b.id && a.assetIDs == b.assetIDs && a.segments == b.segments && a._metadata == b._metadata
        }
    }

    public struct Reasoning: Sendable, Identifiable, Equatable {
        public typealias ID = String

        public var id: String
        public var segments: [Transcript.Segment]
        public var signature: Data?
        public var metadata: [String: GeneratedContent]

        public init(
            id: String = UUID().uuidString, metadata: [String: any ConvertibleToGeneratedContent] = [:],
            segments: [Transcript.Segment], signature: Data? = nil
        ) {
            self.id = id
            self.metadata = metadata.mapValues { $0.generatedContent }
            self.segments = segments
            self.signature = signature
        }

        public static func == (a: Reasoning, b: Reasoning) -> Bool {
            a.id == b.id && a.segments == b.segments && a.signature == b.signature && a.metadata == b.metadata
        }
    }

    public struct DataEntry: Sendable, Identifiable, Equatable {
        public typealias ID = String

        public var id: String
        public var contentType: UTType
        public var content: Data
        public var metadata: GeneratedContent

        public init(
            id: String = UUID().uuidString, contentType: UTType, content: Data,
            metadata: GeneratedContent = GeneratedContent(properties: [:])
        ) {
            self.id = id
            self.contentType = contentType
            self.content = content
            self.metadata = metadata
        }

        public static func == (a: DataEntry, b: DataEntry) -> Bool {
            a.id == b.id && a.contentType == b.contentType && a.content == b.content && a.metadata == b.metadata
        }
    }
}

extension Transcript.ResponseFormat.Kind: Equatable {
    public static func == (a: Transcript.ResponseFormat.Kind, b: Transcript.ResponseFormat.Kind) -> Bool {
        switch (a, b) {
        case (.schema(let one), .schema(let other)): one.debugDescription == other.debugDescription
        }
    }
}

extension Transcript.ToolCalls: RandomAccessCollection {
    public subscript(position: Int) -> Transcript.ToolCall {
        calls[position]
    }

    public var startIndex: Int {
        0
    }

    public var endIndex: Int {
        calls.count
    }
}

public protocol DataEntryRepresentable: Sendable {
    init(_ entry: Transcript.DataEntry) throws
    var transcriptRepresentation: Transcript.DataEntry { get }
}
