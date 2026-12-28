// The promises a type makes to be written by a model, and Swift's own types keeping them.
//
// Used by apps' types marked generable, tools, prompts and responses.
// Uses generated content, generation schemas and prompts.
//
// Main parts, in order: the three protocols, their defaults, then truth values, texts, numbers and lists.

import Foundation

public protocol Generable: ConvertibleFromGeneratedContent, ConvertibleToGeneratedContent {
    associatedtype PartiallyGenerated: ConvertibleFromGeneratedContent = Self
    static var generationSchema: GenerationSchema { get }
}

public protocol ConvertibleFromGeneratedContent: SendableMetatype {
    init(_ content: GeneratedContent) throws
}

public protocol ConvertibleToGeneratedContent: InstructionsRepresentable, PromptRepresentable {
    var generatedContent: GeneratedContent { get }
}

extension ConvertibleToGeneratedContent {
    public var instructionsRepresentation: Instructions {
        Instructions(pieces: [.content(generatedContent)])
    }

    public var promptRepresentation: Prompt {
        Prompt(pieces: [.content(generatedContent)])
    }
}

extension Generable {
    public var promptRepresentation: Prompt {
        Prompt(pieces: [.content(generatedContent)])
    }

    public var instructionsRepresentation: Instructions {
        Instructions(pieces: [.content(generatedContent)])
    }

    public func asPartiallyGenerated() -> Self.PartiallyGenerated {
        if let same = self as? PartiallyGenerated {
            return same
        }
        do {
            return try PartiallyGenerated(generatedContent)
        } catch {
            fatalError("The partial form of \(Self.self) can't be made from its own content: \(error)")
        }
    }
}

extension Optional where Wrapped: Generable {
    public typealias PartiallyGenerated = Wrapped.PartiallyGenerated
}

extension Optional: ConvertibleToGeneratedContent, PromptRepresentable, InstructionsRepresentable
where Wrapped: ConvertibleToGeneratedContent {
    public var generatedContent: GeneratedContent {
        switch self {
        case .none: GeneratedContent(kind: .null)
        case .some(let value): value.generatedContent
        }
    }
}

extension Bool: Generable {
    public static var generationSchema: GenerationSchema {
        GenerationSchema(node: .boolean, name: "Bool")
    }

    public init(_ content: GeneratedContent) throws {
        guard case .bool(let value) = content.kind else {
            throw content.mismatch("GeneratedContent does not contain a Bool.")
        }
        self = value
    }

    public var generatedContent: GeneratedContent {
        GeneratedContent(kind: .bool(self))
    }

    public var promptRepresentation: Prompt {
        Prompt(pieces: [.text("\(self)")])
    }

    public var instructionsRepresentation: Instructions {
        Instructions(pieces: [.text("\(self)")])
    }
}

extension String: Generable {
    public static var generationSchema: GenerationSchema {
        GenerationSchema(node: .string(choices: nil, pattern: nil), name: "String")
    }

    public init(_ content: GeneratedContent) throws {
        guard case .string(let value) = content.kind else {
            throw content.mismatch("GeneratedContent does not contain a String.")
        }
        self = value
    }

    public var generatedContent: GeneratedContent {
        GeneratedContent(kind: .string(self))
    }
}

extension Int: Generable {
    public static var generationSchema: GenerationSchema {
        GenerationSchema(node: .integer(minimum: nil, maximum: nil), name: "Int")
    }

    public init(_ content: GeneratedContent) throws {
        guard case .number(let value) = content.kind else {
            throw content.mismatch("GeneratedContent does not contain Double.")
        }
        guard let whole = content.exactInteger ?? Int(exactly: value) else {
            throw content.mismatch("GeneratedContent does not contain an Int.")
        }
        self = whole
    }

    public var generatedContent: GeneratedContent {
        GeneratedContent(integer: self)
    }

    public var promptRepresentation: Prompt {
        Prompt(pieces: [.text("\(self)")])
    }

    public var instructionsRepresentation: Instructions {
        Instructions(pieces: [.text("\(self)")])
    }
}

extension Float: Generable {
    public static var generationSchema: GenerationSchema {
        GenerationSchema(node: .number(minimum: nil, maximum: nil), name: "Float")
    }

    public init(_ content: GeneratedContent) throws {
        guard case .number(let value) = content.kind else {
            throw content.mismatch("GeneratedContent does not contain Double.")
        }
        self = Float(value)
    }

    public var generatedContent: GeneratedContent {
        GeneratedContent(kind: .number(Double(self)))
    }

    public var promptRepresentation: Prompt {
        Prompt(pieces: [.text("\(self)")])
    }

    public var instructionsRepresentation: Instructions {
        Instructions(pieces: [.text("\(self)")])
    }
}

extension Double: Generable {
    public static var generationSchema: GenerationSchema {
        GenerationSchema(node: .number(minimum: nil, maximum: nil), name: "Double")
    }

    public init(_ content: GeneratedContent) throws {
        guard case .number(let value) = content.kind else {
            throw content.mismatch("GeneratedContent does not contain Double.")
        }
        self = value
    }

    public var generatedContent: GeneratedContent {
        GeneratedContent(kind: .number(self))
    }

    public var promptRepresentation: Prompt {
        Prompt(pieces: [.text("\(self)")])
    }

    public var instructionsRepresentation: Instructions {
        Instructions(pieces: [.text("\(self)")])
    }
}

extension Decimal: Generable {
    public static var generationSchema: GenerationSchema {
        GenerationSchema(node: .number(minimum: nil, maximum: nil), name: "Decimal")
    }

    public init(_ content: GeneratedContent) throws {
        guard case .number(let value) = content.kind else {
            throw content.mismatch("GeneratedContent does not contain Double.")
        }
        self = Decimal(string: jsonNumber(value)) ?? Decimal(value)
    }

    public var generatedContent: GeneratedContent {
        GeneratedContent(kind: .number(NSDecimalNumber(decimal: self).doubleValue))
    }

    public var promptRepresentation: Prompt {
        Prompt(pieces: [.text("\(self)")])
    }

    public var instructionsRepresentation: Instructions {
        Instructions(pieces: [.text("\(self)")])
    }
}

extension Array: Generable where Element: Generable {
    public typealias PartiallyGenerated = [Element.PartiallyGenerated]

    public static var generationSchema: GenerationSchema {
        GenerationSchema.listing(Element.generationSchema, minimum: nil, maximum: nil)
    }
}

extension Array: ConvertibleToGeneratedContent where Element: ConvertibleToGeneratedContent {
    public var generatedContent: GeneratedContent {
        GeneratedContent(kind: .array(map { $0.generatedContent }))
    }
}

extension Array: ConvertibleFromGeneratedContent where Element: ConvertibleFromGeneratedContent {
    public init(_ content: GeneratedContent) throws {
        guard case .array(let elements) = content.kind else {
            throw content.mismatch("GeneratedContent does not contain an Array.")
        }
        self = try elements.map { try Element($0) }
    }
}

extension Never: Generable {
    public static var generationSchema: GenerationSchema {
        GenerationSchema(node: .null, name: "Never")
    }

    public init(_ content: GeneratedContent) throws {
        throw content.mismatch("There is no value of Never.")
    }

    public var generatedContent: GeneratedContent {
        fatalError("There is no such value.")
    }
}
