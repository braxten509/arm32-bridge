// The errors a model or a session gives.
//
// Used by sessions, models and apps' own executors.
// Uses transcript entries and capabilities.
//
// Main parts, in order: the language model's errors and their details, the session's generation errors.

import Foundation

public enum LanguageModelError: LocalizedError {
    case contextSizeExceeded(ContextSizeExceeded)
    case rateLimited(RateLimited)
    case guardrailViolation(GuardrailViolation)
    case refusal(Refusal)
    case unsupportedCapability(UnsupportedCapability)
    case unsupportedTranscriptContent(UnsupportedTranscriptContent)
    case unsupportedGenerationGuide(UnsupportedGenerationGuide)
    case unsupportedLanguageOrLocale(UnsupportedLanguageOrLocale)
    case timeout(Timeout)

    public struct ContextSizeExceeded: Sendable {
        public var contextSize: Int
        public var tokenCount: Int
        public var debugDescription: String
        public var metadata: [String: any Sendable]

        public init(
            contextSize: Int, tokenCount: Int, debugDescription: String, metadata: [String: any Sendable] = [:]
        ) {
            self.contextSize = contextSize
            self.tokenCount = tokenCount
            self.debugDescription = debugDescription
            self.metadata = metadata
        }
    }

    public struct RateLimited: Sendable {
        public var resetDate: Date?
        public var debugDescription: String
        public var metadata: [String: any Sendable]

        public init(resetDate: Date?, debugDescription: String, metadata: [String: any Sendable] = [:]) {
            self.resetDate = resetDate
            self.debugDescription = debugDescription
            self.metadata = metadata
        }
    }

    public struct GuardrailViolation: Sendable {
        public var debugDescription: String
        public var metadata: [String: any Sendable]

        public init(debugDescription: String, metadata: [String: any Sendable] = [:]) {
            self.debugDescription = debugDescription
            self.metadata = metadata
        }
    }

    public struct Refusal: Sendable {
        public var debugDescription: String
        public var metadata: [String: any Sendable]
        let reason: String

        public init(explanation: String, debugDescription: String, metadata: [String: any Sendable] = [:]) {
            reason = explanation
            self.debugDescription = debugDescription
            self.metadata = metadata
        }

        public nonisolated(nonsending) var explanation: LanguageModelSession.Response<String> {
            get async throws {
                LanguageModelSession.Response(text: reason)
            }
        }

        public var explanationStream: LanguageModelSession.ResponseStream<String> {
            LanguageModelSession.ResponseStream(finished: LanguageModelSession.Response(text: reason))
        }
    }

    public struct UnsupportedCapability: Sendable {
        public var capability: LanguageModelCapabilities.Capability
        public var debugDescription: String
        public var metadata: [String: any Sendable]

        public init(
            capability: LanguageModelCapabilities.Capability, debugDescription: String,
            metadata: [String: any Sendable] = [:]
        ) {
            self.capability = capability
            self.debugDescription = debugDescription
            self.metadata = metadata
        }
    }

    public struct UnsupportedTranscriptContent: Sendable {
        public var unsupportedContent: [Transcript.Entry]
        public var debugDescription: String
        public var metadata: [String: any Sendable]

        public init(
            unsupportedContent: [Transcript.Entry], debugDescription: String, metadata: [String: any Sendable] = [:]
        ) {
            self.unsupportedContent = unsupportedContent
            self.debugDescription = debugDescription
            self.metadata = metadata
        }
    }

    public struct UnsupportedGenerationGuide: Sendable {
        public var schemaName: String?
        public var debugDescription: String
        public var metadata: [String: any Sendable]

        public init(schemaName: String?, debugDescription: String, metadata: [String: any Sendable] = [:]) {
            self.schemaName = schemaName
            self.debugDescription = debugDescription
            self.metadata = metadata
        }
    }

    public struct UnsupportedLanguageOrLocale: Sendable {
        public var languageCode: Locale.LanguageCode
        public var debugDescription: String
        public var metadata: [String: any Sendable]

        public init(
            languageCode: Locale.LanguageCode, debugDescription: String, metadata: [String: any Sendable] = [:]
        ) {
            self.languageCode = languageCode
            self.debugDescription = debugDescription
            self.metadata = metadata
        }
    }

    public struct Timeout: Sendable {
        public var debugDescription: String
        public var metadata: [String: any Sendable]

        public init(debugDescription: String, metadata: [String: any Sendable] = [:]) {
            self.debugDescription = debugDescription
            self.metadata = metadata
        }
    }

    public var errorDescription: String? {
        switch self {
        case .contextSizeExceeded: "The conversation is too long for the model."
        case .rateLimited: "The model is asked too often."
        case .guardrailViolation: "The model's safety rules refused the request."
        case .refusal: "The model refused to answer."
        case .unsupportedCapability: "The model can't do what was asked."
        case .unsupportedTranscriptContent: "The model can't read part of the conversation."
        case .unsupportedGenerationGuide: "The model can't follow one of the guides."
        case .unsupportedLanguageOrLocale: "The model doesn't speak this language."
        case .timeout: "The model took too long."
        }
    }
}

extension LanguageModelError: CustomDebugStringConvertible {
    public var debugDescription: String {
        switch self {
        case .contextSizeExceeded(let detail): detail.debugDescription
        case .rateLimited(let detail): detail.debugDescription
        case .guardrailViolation(let detail): detail.debugDescription
        case .refusal(let detail): detail.debugDescription
        case .unsupportedCapability(let detail): detail.debugDescription
        case .unsupportedTranscriptContent(let detail): detail.debugDescription
        case .unsupportedGenerationGuide(let detail): detail.debugDescription
        case .unsupportedLanguageOrLocale(let detail): detail.debugDescription
        case .timeout(let detail): detail.debugDescription
        }
    }
}

extension LanguageModelSession {
    public enum GenerationError: Swift.Error, LocalizedError {
        case exceededContextWindowSize(Context)
        case assetsUnavailable(Context)
        case guardrailViolation(Context)
        case unsupportedGuide(Context)
        case unsupportedLanguageOrLocale(Context)
        case decodingFailure(Context)
        case rateLimited(Context)
        case concurrentRequests(Context)
        case refusal(Refusal, Context)

        public struct Context: Sendable {
            public let debugDescription: String

            public init(debugDescription: String) {
                self.debugDescription = debugDescription
            }
        }

        public struct Refusal: Sendable {
            let entries: [Transcript.Entry]

            public init(transcriptEntries: [Transcript.Entry]) {
                entries = transcriptEntries
            }

            public nonisolated(nonsending) var explanation: LanguageModelSession.Response<String> {
                get async throws {
                    LanguageModelSession.Response(text: told)
                }
            }

            public var explanationStream: LanguageModelSession.ResponseStream<String> {
                LanguageModelSession.ResponseStream(finished: LanguageModelSession.Response(text: told))
            }

            private var told: String {
                entries.compactMap { entry in
                    if case .response(let response) = entry { return text(of: response.segments) }
                    return nil
                }.joined(separator: "\n")
            }
        }

        public var errorDescription: String? {
            switch self {
            case .exceededContextWindowSize: "Exceeded model context window size"
            case .assetsUnavailable: "Model assets are unavailable"
            case .guardrailViolation: "Detected content likely to be unsafe"
            case .unsupportedGuide: "An unsupported generation guide was used"
            case .unsupportedLanguageOrLocale: "An unsupported language or locale was used"
            case .decodingFailure: "Failed to deserialize a Generable type from model output"
            case .rateLimited: "Exceeded rate limit"
            case .concurrentRequests: Self.tooSoon + " \n" + Self.wait
            case .refusal: "The model refused to answer"
            }
        }

        public var recoverySuggestion: String? {
            switch self {
            case .exceededContextWindowSize: "Start a new session or try again with a shorter prompt"
            case .assetsUnavailable: "Try again later after assets have finished downloading"
            case .guardrailViolation: "Try a different prompt"
            case .unsupportedGuide: "Change the parameters of the generation guide to a supported value"
            case .unsupportedLanguageOrLocale: "Use a supported language or locale"
            case .decodingFailure: "Try a larger value for `GenerationOptions(maximumResponseTokens:)`"
            case .rateLimited: "Try again later"
            case .concurrentRequests: Self.wait
            case .refusal: "Try a different prompt"
            }
        }

        public var failureReason: String? {
            switch self {
            case .exceededContextWindowSize: "Exceeded model context window size"
            case .assetsUnavailable: "Model assets are unavailable"
            case .guardrailViolation: "Detected content likely to be unsafe"
            case .unsupportedGuide: "One or more guides contain unsupported values"
            case .unsupportedLanguageOrLocale: "An unsupported language or locale was used"
            case .decodingFailure: "Cause may be insufficient maximum response token limit"
            case .rateLimited: "Exceeded rate limit"
            case .concurrentRequests: Self.tooSoon
            case .refusal: "The model refused to answer"
            }
        }

        private static var tooSoon: String {
            "Attempted to call respond(to:) a second time before the model finished responding to the previous prompt."
        }

        private static var wait: String {
            "You should observe the `isResponding` property on `LanguageModelSession` and wait until it becomes "
                + "false before submitting another prompt."
        }
    }

    public struct ToolCallError: Swift.Error, LocalizedError {
        public var tool: any Tool
        public var underlyingError: any Swift.Error

        public init(tool: any Tool, underlyingError: any Swift.Error) {
            self.tool = tool
            self.underlyingError = underlyingError
        }

        public var errorDescription: String? {
            "The tool \(tool.name) failed: \(underlyingError.localizedDescription)"
        }
    }

    public enum Error: LocalizedError {
        case concurrentRequests
        case transcriptMutationWhileResponding

        public var errorDescription: String? {
            switch self {
            case .concurrentRequests: "The session is already answering."
            case .transcriptMutationWhileResponding: "The conversation was changed while the model was answering."
            }
        }
    }
}

extension LanguageModelSession.Error: CustomDebugStringConvertible {
    public var debugDescription: String {
        errorDescription ?? ""
    }
}

extension LanguageModelSession.Error: Equatable {}
extension LanguageModelSession.Error: Hashable {}
