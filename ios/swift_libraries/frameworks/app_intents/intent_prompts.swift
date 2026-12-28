// A prompt for a language model as an intent's value, and the stream of its answers.
//
// Used by intents that hand text and files to a model. This phone has no such model.
// Uses the value protocol, the display representations and `IntentFile`.
//
// Main parts, in order: the prompt and what makes it a value, then the stream.

import Foundation

public struct IntentPrompt: Sendable {
    public var text: String
    public var files: [IntentFile]

    public init(text: String, files: [IntentFile]) {
        self.text = text
        self.files = files
    }
}

extension IntentPrompt: _SystemIntentValue {
    public typealias ValueType = IntentPrompt
    public typealias UnwrappedType = IntentPrompt

    public static let typeDisplayRepresentation: TypeDisplayRepresentation = "Prompt"

    public var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: LocalizedStringResource(stringLiteral: text))
    }

    public static var defaultResolverSpecification: some ResolverSpecification {
        EmptyResolverSpecification<IntentPrompt>()
    }
}

public struct IntentResponseStream<Value> {}
