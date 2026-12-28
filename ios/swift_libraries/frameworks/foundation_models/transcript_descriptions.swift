// How each part of a transcript reads as text.
//
// Used by apps that print a conversation.
// Uses transcript entries.
//
// Main parts, in order: segments, then entries.

import Foundation

extension Transcript.Entry: CustomStringConvertible {
    public var description: String {
        switch self {
        case .instructions(let entry): entry.description
        case .prompt(let entry): entry.description
        case .toolCalls(let entry): entry.description
        case .toolOutput(let entry): entry.description
        case .response(let entry): entry.description
        case .reasoning(let entry): entry.description
        case .data(let entry): entry.description
        }
    }
}

extension Transcript.Segment: CustomStringConvertible {
    public var description: String {
        switch self {
        case .text(let segment): segment.description
        case .structure(let segment): segment.description
        case .attachment(let segment): segment.description
        }
    }
}

extension Transcript.TextSegment: CustomStringConvertible {
    public var description: String {
        content
    }
}

extension Transcript.StructuredSegment: CustomStringConvertible {
    public var description: String {
        content.jsonString
    }
}

extension Transcript.AttachmentSegment: CustomStringConvertible {
    public var description: String {
        label ?? "Attachment"
    }
}

extension Transcript.DataEntry: CustomStringConvertible {
    public var description: String {
        "(Data) \(contentType.identifier), \(content.count) bytes"
    }
}

extension Transcript.Reasoning {
    public var description: String {
        "(Reasoning) " + text(of: segments)
    }
}

extension Transcript.Reasoning: CustomStringConvertible {}

extension Transcript.Instructions: CustomStringConvertible {
    public var description: String {
        var result = "(Instructions) " + text(of: segments)
        if !toolDefinitions.isEmpty {
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.sortedKeys]
            let tools = toolDefinitions.map {
                WrittenFunction(name: $0.name, description: $0.description, parameters: $0.parameters)
            }
            if let data = try? encoder.encode(tools) {
                result += "\nTool Definitions: " + String(decoding: data, as: UTF8.self)
            }
        }
        return result
    }
}

extension Transcript.Prompt: CustomStringConvertible {
    public var description: String {
        "(Prompt) " + text(of: segments) + "\nResponse Format: " + (responseFormat?.name ?? "<nil>")
    }
}

extension Transcript.ResponseFormat: CustomStringConvertible {
    public var description: String {
        "ResponseFormat(name: \(name))"
    }
}

extension Transcript.ToolCalls: CustomStringConvertible {
    public var description: String {
        "(ToolCalls) " + map { $0.description }.joined(separator: ", ")
    }
}

extension Transcript.ToolCall: CustomStringConvertible {
    public var description: String {
        "\(toolName): \(arguments.jsonString)"
    }
}

extension Transcript.ToolOutput: CustomStringConvertible {
    public var description: String {
        "(ToolOutput \(toolName)) " + text(of: segments)
    }
}

extension Transcript.Response: CustomStringConvertible {
    public var description: String {
        "(Response) " + text(of: segments)
    }
}
