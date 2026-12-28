// Prompts and instructions: ordered pieces of text, structured content and attachments.
//
// Used by sessions, tools and the builders apps write them with.
// Uses generated content and transcript attachments.
//
// Main parts, in order: the pieces, instructions, prompts, their builders and texts keeping the promises.

import Foundation

enum PromptPiece: Sendable {
    case text(String)
    case content(GeneratedContent)
    case attachment(Transcript.Attachment, label: String?)
}

public struct Instructions: Sendable {
    var pieces: [PromptPiece]

    init(pieces: [PromptPiece]) {
        self.pieces = pieces
    }

    public init(_ content: some InstructionsRepresentable) {
        pieces = content.instructionsRepresentation.pieces
    }

    @usableFromInline
    internal init<each I>(_ components: repeat each I) where repeat each I: InstructionsRepresentable {
        var all: [PromptPiece] = []
        for component in repeat each components {
            all += component.instructionsRepresentation.pieces
        }
        pieces = all
    }

    public init(@InstructionsBuilder _ content: () throws -> Instructions) rethrows {
        self = try content()
    }
}

public protocol InstructionsRepresentable {
    @InstructionsBuilder var instructionsRepresentation: Instructions { get }
}

extension Instructions: InstructionsRepresentable {
    public var instructionsRepresentation: Instructions {
        self
    }
}

extension String: InstructionsRepresentable {
    public var instructionsRepresentation: Instructions {
        Instructions(pieces: [.text(self)])
    }
}

extension Array: InstructionsRepresentable where Element: InstructionsRepresentable {
    public var instructionsRepresentation: Instructions {
        Instructions(pieces: flatMap { $0.instructionsRepresentation.pieces })
    }
}

@resultBuilder
public struct InstructionsBuilder {
    @_alwaysEmitIntoClient
    public static func buildBlock<each I>(_ components: repeat each I) -> Instructions
    where repeat each I: InstructionsRepresentable {
        Instructions(repeat each components)
    }

    @_alwaysEmitIntoClient
    public static func buildArray(_ instructions: [some InstructionsRepresentable]) -> Instructions {
        Instructions(instructions)
    }

    @_alwaysEmitIntoClient
    public static func buildEither(first component: some InstructionsRepresentable) -> Instructions {
        Instructions(component)
    }

    @_alwaysEmitIntoClient
    public static func buildEither(second component: some InstructionsRepresentable) -> Instructions {
        Instructions(component)
    }

    @_alwaysEmitIntoClient
    public static func buildOptional(_ instructions: Instructions?) -> Instructions {
        instructions ?? Instructions()
    }

    @_alwaysEmitIntoClient
    public static func buildLimitedAvailability(_ instructions: some InstructionsRepresentable) -> Instructions {
        Instructions(instructions)
    }

    @_disfavoredOverload
    @_alwaysEmitIntoClient
    public static func buildExpression<I>(_ expression: I) -> I where I: InstructionsRepresentable {
        expression
    }

    @_alwaysEmitIntoClient
    public static func buildExpression(_ expression: Instructions) -> Instructions {
        expression
    }

    @_alwaysEmitIntoClient
    public static func buildExpression<T>(_ expression: T) -> Instructions {
        fatalError()
    }
}

public struct Prompt: Sendable {
    var pieces: [PromptPiece]

    init(pieces: [PromptPiece]) {
        self.pieces = pieces
    }

    public init(_ content: some PromptRepresentable) {
        pieces = content.promptRepresentation.pieces
    }

    @usableFromInline
    internal init<each P>(_ components: repeat each P) where repeat each P: PromptRepresentable {
        var all: [PromptPiece] = []
        for component in repeat each components {
            all += component.promptRepresentation.pieces
        }
        pieces = all
    }

    public init(@PromptBuilder _ content: () throws -> Prompt) rethrows {
        self = try content()
    }
}

public protocol PromptRepresentable {
    @PromptBuilder var promptRepresentation: Prompt { get }
}

extension Prompt: PromptRepresentable {
    public var promptRepresentation: Prompt {
        self
    }
}

extension String: PromptRepresentable {
    public var promptRepresentation: Prompt {
        Prompt(pieces: [.text(self)])
    }
}

extension Array: PromptRepresentable where Element: PromptRepresentable {
    public var promptRepresentation: Prompt {
        Prompt(pieces: flatMap { $0.promptRepresentation.pieces })
    }
}

@resultBuilder
public struct PromptBuilder {
    @_alwaysEmitIntoClient
    public static func buildBlock<each P>(_ components: repeat each P) -> Prompt
    where repeat each P: PromptRepresentable {
        Prompt(repeat each components)
    }

    @_alwaysEmitIntoClient
    public static func buildArray(_ prompts: [some PromptRepresentable]) -> Prompt {
        Prompt(prompts)
    }

    @_alwaysEmitIntoClient
    public static func buildEither(first component: some PromptRepresentable) -> Prompt {
        Prompt(component)
    }

    @_alwaysEmitIntoClient
    public static func buildEither(second component: some PromptRepresentable) -> Prompt {
        Prompt(component)
    }

    @_alwaysEmitIntoClient
    public static func buildOptional(_ component: Prompt?) -> Prompt {
        component ?? Prompt()
    }

    @_alwaysEmitIntoClient
    public static func buildLimitedAvailability(_ prompt: some PromptRepresentable) -> Prompt {
        Prompt(prompt)
    }

    @_disfavoredOverload
    @_alwaysEmitIntoClient
    public static func buildExpression<P>(_ expression: P) -> P where P: PromptRepresentable {
        expression
    }

    @_alwaysEmitIntoClient
    public static func buildExpression(_ expression: Prompt) -> Prompt {
        expression
    }

    @_alwaysEmitIntoClient
    public static func buildExpression<T>(_ expression: T) -> Prompt {
        fatalError()
    }
}

/// The words of a list of pieces, as a model or a person would read them.
func spelled(_ pieces: [PromptPiece]) -> String {
    pieces.map { piece in
        switch piece {
        case .text(let text): text
        case .content(let content): content.jsonString
        case .attachment(_, let label): label ?? "attachment"
        }
    }.joined(separator: "\n")
}
