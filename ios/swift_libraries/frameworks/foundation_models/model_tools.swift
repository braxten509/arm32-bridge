// Tools: an app's own functions a model may call.
//
// Used by sessions and dynamic instructions.
// Uses generation schemas and prompts.
//
// Main parts, in order: the tool protocol, its defaults, the call by any tool, then image references.

import Foundation

public protocol Tool<Arguments, Output>: Sendable {
    associatedtype Output: PromptRepresentable
    associatedtype Arguments: ConvertibleFromGeneratedContent
    var name: String { get }
    var description: String { get }
    var parameters: GenerationSchema { get }
    var includesSchemaInInstructions: Bool { get }
    @concurrent func call(arguments: Self.Arguments) async throws -> Self.Output
}

extension Tool {
    public var name: String {
        String(describing: Self.self)
    }

    public var includesSchemaInInstructions: Bool {
        true
    }
}

extension Tool where Self.Arguments: Generable {
    public var parameters: GenerationSchema {
        Arguments.generationSchema
    }
}

extension Tool where Self.Arguments == String {
    public var parameters: GenerationSchema {
        String.generationSchema
    }
}

extension Tool where Self.Arguments == Int {
    public var parameters: GenerationSchema {
        Int.generationSchema
    }
}

extension Tool where Self.Arguments == Double {
    public var parameters: GenerationSchema {
        Double.generationSchema
    }
}

extension Tool where Self.Arguments == Float {
    public var parameters: GenerationSchema {
        Float.generationSchema
    }
}

extension Tool where Self.Arguments == Decimal {
    public var parameters: GenerationSchema {
        Decimal.generationSchema
    }
}

extension Tool where Self.Arguments == Bool {
    public var parameters: GenerationSchema {
        Bool.generationSchema
    }
}

/// Runs a tool of any kind with arguments a model wrote.
func callTool<Called: Tool>(_ tool: Called, _ arguments: GeneratedContent) async throws -> Prompt {
    let read = try Called.Arguments(arguments)
    let output = try await tool.call(arguments: read)
    return output.promptRepresentation
}

public struct ImageReference: Sendable, Equatable {
    public let attachmentLabel: String

    public static func == (a: ImageReference, b: ImageReference) -> Bool {
        a.attachmentLabel == b.attachmentLabel
    }

    public func resolved(in transcript: some Sequence<Transcript.Entry>) -> Transcript.ImageAttachment? {
        var found: Transcript.ImageAttachment?
        for entry in transcript {
            let segments: [Transcript.Segment]
            switch entry {
            case .prompt(let prompt): segments = prompt.segments
            case .instructions(let instructions): segments = instructions.segments
            case .toolOutput(let output): segments = output.segments
            case .response(let response): segments = response.segments
            default: continue
            }
            for segment in segments {
                if case .attachment(let attachment) = segment, attachment.label == attachmentLabel,
                    case .image(let image) = attachment.content {
                    found = image
                }
            }
        }
        return found
    }

    nonisolated public struct PartiallyGenerated: Identifiable, nonisolated ConvertibleFromGeneratedContent,
        Equatable {
        public typealias ID = GenerationID

        public var id: GenerationID
        public var attachmentLabel: String.PartiallyGenerated?

        nonisolated public init(_ content: GeneratedContent) throws {
            id = content.id ?? GenerationID()
            attachmentLabel = try content.value(String?.self, forProperty: "attachmentLabel")
        }

        public static func == (a: PartiallyGenerated, b: PartiallyGenerated) -> Bool {
            a.id == b.id && a.attachmentLabel == b.attachmentLabel
        }
    }
}

extension ImageReference: nonisolated Generable {
    nonisolated public static var generationSchema: GenerationSchema {
        GenerationSchema(
            type: ImageReference.self,
            properties: [GenerationSchema.Property(name: "attachmentLabel", type: String.self)])
    }

    nonisolated public var generatedContent: GeneratedContent {
        GeneratedContent(
            kind: .structure(
                properties: ["attachmentLabel": GeneratedContent(kind: .string(attachmentLabel))],
                orderedKeys: ["attachmentLabel"]))
    }

    nonisolated public init(_ content: GeneratedContent) throws {
        attachmentLabel = try content.value(String.self, forProperty: "attachmentLabel")
    }
}

public struct ImageAttachmentContent: Sendable, Equatable {
    let image: Transcript.ImageAttachment

    public static func == (a: ImageAttachmentContent, b: ImageAttachmentContent) -> Bool {
        a.image == b.image
    }
}

public struct Attachment<Content> {
    var piece: Transcript.Attachment
    var title: String?

    init(piece: Transcript.Attachment, title: String?) {
        self.piece = piece
        self.title = title
    }

    public func label(_ label: String) -> Attachment<Content> {
        Attachment(piece: piece, title: label)
    }
}

extension Attachment where Content: DataAttachmentRepresentable {
    public init(_ content: Content) {
        self.init(piece: .data(content.transcriptRepresentation), title: nil)
    }
}

extension Attachment: PromptRepresentable, InstructionsRepresentable {
    public var promptRepresentation: Prompt {
        Prompt(pieces: [.attachment(piece, label: title)])
    }

    public var instructionsRepresentation: Instructions {
        Instructions(pieces: [.attachment(piece, label: title)])
    }
}
