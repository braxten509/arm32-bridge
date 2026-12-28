// The events an app's model writes into its channel, and what a session makes of them.
//
// Used by custom model executors and the session's request loop.
// Uses the executor channel and transcript entries.
//
// Main parts, in order: the event and its parts, the actions, then the round that collects them.

import Foundation
import UniformTypeIdentifiers

extension LanguageModelExecutorGenerationChannel {
    public struct Event: Sendable {
        enum Kind: Sendable {
            case response(Response)
            case reasoning(Reasoning)
            case toolCalls(ToolCalls)
            case data(DataEntry)
        }

        let kind: Kind

        public static func response(entryID: String? = nil, action: Response.Action) -> Event {
            Event(kind: .response(Response(entryID: entryID, action: action)))
        }

        public static func reasoning(entryID: String? = nil, action: Reasoning.Action) -> Event {
            Event(kind: .reasoning(Reasoning(entryID: entryID, action: action)))
        }

        public static func toolCalls(entryID: String? = nil, action: ToolCalls.Action) -> Event {
            Event(kind: .toolCalls(ToolCalls(entryID: entryID, action: action)))
        }

        public static func data(entryID: String? = nil, action: DataEntry.Action) -> Event {
            Event(kind: .data(DataEntry(entryID: entryID, action: action)))
        }
    }

    public struct Metadata: Sendable {
        public var values: [String: GeneratedContent]
    }

    public struct Usage: Sendable {
        public struct Input: Sendable {
            public var totalTokenCount: Int
            public var cachedTokenCount: Int

            public init(totalTokenCount: Int, cachedTokenCount: Int) {
                self.totalTokenCount = totalTokenCount
                self.cachedTokenCount = cachedTokenCount
            }
        }

        public struct Output: Sendable {
            public var totalTokenCount: Int
            public var reasoningTokenCount: Int

            public init(totalTokenCount: Int, reasoningTokenCount: Int) {
                self.totalTokenCount = totalTokenCount
                self.reasoningTokenCount = reasoningTokenCount
            }
        }

        public var input: Input
        public var output: Output
        public var metadata: [String: GeneratedContent]

        public init(input: Input, output: Output, metadata: [String: any ConvertibleToGeneratedContent] = [:]) {
            self.input = input
            self.output = output
            self.metadata = metadata.mapValues { $0.generatedContent }
        }

        var counted: LanguageModelSession.Usage {
            LanguageModelSession.Usage(
                input: .init(totalTokenCount: input.totalTokenCount, cachedTokenCount: input.cachedTokenCount),
                output: .init(
                    totalTokenCount: output.totalTokenCount, reasoningTokenCount: output.reasoningTokenCount),
                metadata: metadata)
        }
    }

    public struct TextFragment: Sendable {
        public var content: String
        public var segmentID: String?
        public var tokenCount: Int
    }

    public struct TextSegmentReplacement: Sendable {
        public var content: String
        public var segmentID: String?
        public var tokenCount: Int
    }

    public struct ReasoningSignature: Sendable {
        public var signature: Data
        public var tokenCount: Int
    }

    public struct Response: Sendable {
        public var entryID: String?
        public var action: Action

        public struct Action: Sendable {
            enum Kind: Sendable {
                case append(TextFragment)
                case replace(TextSegmentReplacement)
                case addAttachment(Transcript.AttachmentSegment)
                case removeAttachment(String)
                case metadata(Metadata)
                case usage(Usage)
            }

            let kind: Kind

            public static func appendText(_ text: String, segmentID: String? = nil, tokenCount: Int) -> Action {
                Action(kind: .append(TextFragment(content: text, segmentID: segmentID, tokenCount: tokenCount)))
            }

            public static func replaceTextSegment(
                _ text: String, segmentID: String? = nil, tokenCount: Int
            ) -> Action {
                Action(
                    kind: .replace(TextSegmentReplacement(content: text, segmentID: segmentID, tokenCount: tokenCount)))
            }

            public static func addAttachmentSegment(_ segment: Transcript.AttachmentSegment) -> Action {
                Action(kind: .addAttachment(segment))
            }

            public static func removeAttachmentSegment(id: String) -> Action {
                Action(kind: .removeAttachment(id))
            }

            public static func updateMetadata(_ values: [String: any ConvertibleToGeneratedContent]) -> Action {
                Action(kind: .metadata(Metadata(values: values.mapValues { $0.generatedContent })))
            }

            public static func updateUsage(
                input: Usage.Input, output: Usage.Output,
                metadata: [String: any ConvertibleToGeneratedContent] = [:]
            ) -> Action {
                Action(kind: .usage(Usage(input: input, output: output, metadata: metadata)))
            }
        }
    }

    public struct Reasoning: Sendable {
        public var entryID: String?
        public var action: Action

        public struct Action: Sendable {
            enum Kind: Sendable {
                case append(TextFragment)
                case replace(TextSegmentReplacement)
                case signature(ReasoningSignature)
                case metadata(Metadata)
                case usage(Usage)
            }

            let kind: Kind

            public static func appendText(_ text: String, segmentID: String? = nil, tokenCount: Int) -> Action {
                Action(kind: .append(TextFragment(content: text, segmentID: segmentID, tokenCount: tokenCount)))
            }

            public static func replaceTextSegment(
                _ text: String, segmentID: String? = nil, tokenCount: Int
            ) -> Action {
                Action(
                    kind: .replace(TextSegmentReplacement(content: text, segmentID: segmentID, tokenCount: tokenCount)))
            }

            public static func updateSignature(_ signature: Data, tokenCount: Int) -> Action {
                Action(kind: .signature(ReasoningSignature(signature: signature, tokenCount: tokenCount)))
            }

            public static func updateMetadata(_ values: [String: any ConvertibleToGeneratedContent]) -> Action {
                Action(kind: .metadata(Metadata(values: values.mapValues { $0.generatedContent })))
            }

            public static func updateUsage(
                input: Usage.Input, output: Usage.Output,
                metadata: [String: any ConvertibleToGeneratedContent] = [:]
            ) -> Action {
                Action(kind: .usage(Usage(input: input, output: output, metadata: metadata)))
            }
        }
    }

    public struct ToolCalls: Sendable {
        public var entryID: String?
        public var action: Action

        public struct Action: Sendable {
            enum Kind: Sendable {
                case call(ToolCall)
                case remove(String)
                case metadata(Metadata)
                case usage(Usage)
            }

            let kind: Kind

            public static func toolCall(id: String, name: String, action: ToolCall.Action) -> Action {
                Action(kind: .call(ToolCall(id: id, name: name, action: action)))
            }

            public static func removeToolCall(id: String) -> Action {
                Action(kind: .remove(id))
            }

            public static func updateMetadata(_ values: [String: any ConvertibleToGeneratedContent]) -> Action {
                Action(kind: .metadata(Metadata(values: values.mapValues { $0.generatedContent })))
            }

            public static func updateUsage(
                input: Usage.Input, output: Usage.Output,
                metadata: [String: any ConvertibleToGeneratedContent] = [:]
            ) -> Action {
                Action(kind: .usage(Usage(input: input, output: output, metadata: metadata)))
            }
        }

        public struct ToolCall: Sendable {
            public var id: String
            public var name: String
            public var action: Action

            public struct ArgumentsFragment: Sendable {
                public var content: String
                public var tokenCount: Int
            }

            public struct Action: Sendable {
                enum Kind: Sendable {
                    case append(ArgumentsFragment)
                    case metadata(Metadata)
                }

                let kind: Kind

                public static func appendArguments(_ content: String, tokenCount: Int) -> Action {
                    Action(kind: .append(ArgumentsFragment(content: content, tokenCount: tokenCount)))
                }

                public static func updateMetadata(_ values: [String: any ConvertibleToGeneratedContent]) -> Action {
                    Action(kind: .metadata(Metadata(values: values.mapValues { $0.generatedContent })))
                }
            }
        }
    }

    public struct DataEntry: Sendable {
        public var entryID: String?
        public var action: Action

        public struct Update: Sendable {
            public var contentType: UTType
            public var content: Data
            public var metadata: GeneratedContent
        }

        public struct Action: Sendable {
            let update: Update

            public static func update(
                contentType: UTType, content: Data,
                metadata: GeneratedContent = GeneratedContent(properties: [:])
            ) -> Action {
                Action(update: Update(contentType: contentType, content: content, metadata: metadata))
            }
        }
    }
}
