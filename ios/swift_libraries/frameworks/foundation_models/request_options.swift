// How an answer is asked for: sampling, temperature, tool calling, reasoning and feedback.
//
// Used by sessions, prompts in transcripts and custom model executors.
// Uses nothing but Foundation.
//
// Main parts, in order: generation options, context options, then feedback about an answer.

import Foundation

public struct GenerationOptions: Sendable, Equatable {
    public struct SamplingMode: Sendable, Equatable {
        public enum Kind: Sendable, Equatable {
            case greedy
            case randomTopK(_: Int, seed: UInt64?)
            case randomProbabilityThreshold(_: Double, seed: UInt64?)

            public static func == (a: Kind, b: Kind) -> Bool {
                switch (a, b) {
                case (.greedy, .greedy): true
                case (.randomTopK(let one, let first), .randomTopK(let other, let second)):
                    one == other && first == second
                case (.randomProbabilityThreshold(let one, let first),
                    .randomProbabilityThreshold(let other, let second)):
                    one == other && first == second
                default: false
                }
            }
        }

        public let kind: Kind

        public static var greedy: SamplingMode {
            SamplingMode(kind: .greedy)
        }

        public static func random(top k: Int, seed: UInt64? = nil) -> SamplingMode {
            SamplingMode(kind: .randomTopK(k, seed: seed))
        }

        public static func random(probabilityThreshold: Double, seed: UInt64? = nil) -> SamplingMode {
            SamplingMode(kind: .randomProbabilityThreshold(probabilityThreshold, seed: seed))
        }

        public static func == (a: SamplingMode, b: SamplingMode) -> Bool {
            a.kind == b.kind
        }
    }

    public struct ToolCallingMode: Sendable, Equatable {
        public enum Kind: Sendable, Equatable {
            case allowed
            case required
            case disallowed
        }

        public var kind: Kind

        public static let allowed = ToolCallingMode(kind: .allowed)
        public static let required = ToolCallingMode(kind: .required)
        public static let disallowed = ToolCallingMode(kind: .disallowed)

        public static func == (a: ToolCallingMode, b: ToolCallingMode) -> Bool {
            a.kind == b.kind
        }
    }

    public var sampling: SamplingMode?
    public var temperature: Double?
    public var maximumResponseTokens: Int?
    public var toolCallingMode: ToolCallingMode?

    public init(samplingMode: SamplingMode? = nil, temperature: Double? = nil, maximumResponseTokens: Int? = nil) {
        sampling = samplingMode
        self.temperature = temperature
        self.maximumResponseTokens = maximumResponseTokens
    }

    public var samplingMode: SamplingMode? {
        get { sampling }
        set { sampling = newValue }
    }

    public init(
        samplingMode: SamplingMode? = nil, temperature: Double? = nil, maximumResponseTokens: Int? = nil,
        toolCallingMode: ToolCallingMode?
    ) {
        sampling = samplingMode
        self.temperature = temperature
        self.maximumResponseTokens = maximumResponseTokens
        self.toolCallingMode = toolCallingMode
    }

    public init(sampling: SamplingMode?, temperature: Double? = nil, maximumResponseTokens: Int? = nil) {
        self.sampling = sampling
        self.temperature = temperature
        self.maximumResponseTokens = maximumResponseTokens
    }

    public static func == (a: GenerationOptions, b: GenerationOptions) -> Bool {
        a.sampling == b.sampling && a.temperature == b.temperature
            && a.maximumResponseTokens == b.maximumResponseTokens && a.toolCallingMode == b.toolCallingMode
    }
}

extension GenerationOptions.ToolCallingMode.Kind: Hashable {}

public struct ContextOptions: Sendable, Equatable {
    public enum ReasoningLevel: Sendable, Equatable {
        case light
        case moderate
        case deep
        case custom(String)

        public static func == (a: ReasoningLevel, b: ReasoningLevel) -> Bool {
            switch (a, b) {
            case (.light, .light), (.moderate, .moderate), (.deep, .deep): true
            case (.custom(let one), .custom(let other)): one == other
            default: false
            }
        }
    }

    public var includeSchemaInPrompt: Bool?
    public var reasoningLevel: ReasoningLevel?

    public init(includeSchemaInPrompt: Bool? = nil, reasoningLevel: ReasoningLevel? = nil) {
        self.includeSchemaInPrompt = includeSchemaInPrompt
        self.reasoningLevel = reasoningLevel
    }

    public static func == (a: ContextOptions, b: ContextOptions) -> Bool {
        a.includeSchemaInPrompt == b.includeSchemaInPrompt && a.reasoningLevel == b.reasoningLevel
    }
}

public struct LanguageModelFeedback {
    public enum Sentiment: Sendable, CaseIterable {
        case positive
        case negative
        case neutral

        nonisolated public static var allCases: [Sentiment] {
            [.positive, .negative, .neutral]
        }
    }

    public struct Issue: Sendable {
        public enum Category: Sendable, CaseIterable {
            case unhelpful
            case tooVerbose
            case didNotFollowInstructions
            case incorrect
            case stereotypeOrBias
            case suggestiveOrSexual
            case vulgarOrOffensive
            case triggeredGuardrailUnexpectedly

            nonisolated public static var allCases: [Category] {
                [
                    .unhelpful, .tooVerbose, .didNotFollowInstructions, .incorrect, .stereotypeOrBias,
                    .suggestiveOrSexual, .vulgarOrOffensive, .triggeredGuardrailUnexpectedly,
                ]
            }
        }

        let category: Category
        let explanation: String?

        public init(category: Category, explanation: String? = nil) {
            self.category = category
            self.explanation = explanation
        }
    }
}

extension LanguageModelFeedback.Sentiment: Equatable {}
extension LanguageModelFeedback.Sentiment: Hashable {}
extension LanguageModelFeedback.Issue.Category: Equatable {}
extension LanguageModelFeedback.Issue.Category: Hashable {}
