// The models a session can talk to: the phone's own, Apple's server model, and an app's own.
//
// Used by sessions and apps asking what is possible on this phone.
// Uses model errors and the executor protocol.
//
// Main parts, in order: the model protocol and capabilities, the system model, its adapter, the server
// model. This phone has none of Apple's models, so both say the device is not eligible.

import Foundation
import Observation
import UniformTypeIdentifiers

public protocol LanguageModel: Sendable {
    associatedtype Executor: LanguageModelExecutor where Self == Self.Executor.Model
    var capabilities: LanguageModelCapabilities { get }
    var executorConfiguration: Self.Executor.Configuration { get }
    nonisolated(nonsending) func supportsDataAttachmentType(_ type: UTType) async throws -> Bool
    nonisolated(nonsending) func supportsDataEntryType(_ type: UTType) async throws -> Bool
}

extension LanguageModel {
    public nonisolated(nonsending) func supportsDataAttachmentType(_ type: UTType) async throws -> Bool {
        false
    }

    public nonisolated(nonsending) func supportsDataEntryType(_ type: UTType) async throws -> Bool {
        false
    }
}

public struct LanguageModelCapabilities: Sendable {
    public struct Capability: Sendable, Hashable {
        let name: String

        public static func == (a: Capability, b: Capability) -> Bool {
            a.name == b.name
        }

        public func hash(into hasher: inout Hasher) {
            hasher.combine(name)
        }

        public var hashValue: Int {
            var hasher = Hasher()
            hash(into: &hasher)
            return hasher.finalize()
        }

        public static var vision: Capability {
            Capability(name: "vision")
        }

        public static var guidedGeneration: Capability {
            Capability(name: "guidedGeneration")
        }

        public static var reasoning: Capability {
            Capability(name: "reasoning")
        }

        public static var toolCalling: Capability {
            Capability(name: "toolCalling")
        }
    }

    private let held: [Capability]

    public init(_ capabilities: [Capability]) {
        held = capabilities
    }

    public func contains(_ capability: Capability) -> Bool {
        held.contains(capability)
    }
}

final public class SystemLanguageModel: Sendable {
    public struct UseCase: Sendable, Equatable {
        let name: String

        public static let general = UseCase(name: "general")
        public static let contentTagging = UseCase(name: "contentTagging")

        public static func == (a: UseCase, b: UseCase) -> Bool {
            a.name == b.name
        }
    }

    public struct Guardrails: Sendable {
        let isPermissive: Bool

        public static let `default` = Guardrails(isPermissive: false)
        public static let permissiveContentTransformations = Guardrails(isPermissive: true)
    }

    @frozen public enum Availability: Equatable, Sendable {
        case available
        case unavailable(UnavailableReason)

        public enum UnavailableReason: Equatable, Sendable {
            case deviceNotEligible
            case appleIntelligenceNotEnabled
            case modelNotReady

            public static func == (a: UnavailableReason, b: UnavailableReason) -> Bool {
                a.index == b.index
            }

            public func hash(into hasher: inout Hasher) {
                hasher.combine(index)
            }

            public var hashValue: Int {
                var hasher = Hasher()
                hash(into: &hasher)
                return hasher.finalize()
            }

            private var index: Int {
                switch self {
                case .deviceNotEligible: 0
                case .appleIntelligenceNotEnabled: 1
                case .modelNotReady: 2
                }
            }
        }

        public static func == (a: Availability, b: Availability) -> Bool {
            switch (a, b) {
            case (.available, .available): true
            case (.unavailable(let one), .unavailable(let other)): one == other
            default: false
            }
        }
    }

    public struct Variant: Sendable, Hashable {
        public let displayName: String

        public static var core3: Variant {
            Variant(displayName: "Core 3")
        }

        public static var coreAdvanced3: Variant {
            Variant(displayName: "Core Advanced 3")
        }
    }

    public static var `default`: SystemLanguageModel {
        shared
    }

    private static let shared = SystemLanguageModel()

    public convenience init(useCase: UseCase = .general, guardrails: Guardrails = Guardrails.default) {
        self.init()
    }

    public convenience init(adapter: Adapter, guardrails: Guardrails = .default) {
        self.init()
    }

    private init() {}

    public final var availability: Availability {
        .unavailable(.deviceNotEligible)
    }

    public final var isAvailable: Bool {
        false
    }

    public final var supportedLanguages: Set<Locale.Language> {
        []
    }

    public final func supportsLocale(_ locale: Locale = Locale.current) -> Bool {
        false
    }

    public final var contextSize: Int {
        _contextSize
    }

    @usableFromInline
    final internal var _contextSize: Int {
        4096
    }

    public final var variant: Variant {
        .core3
    }

    public nonisolated(nonsending) final func tokenCount(for prompt: some PromptRepresentable) async throws -> Int {
        throw assetsMissing()
    }

    public nonisolated(nonsending) final func tokenCount(for instructions: Instructions) async throws -> Int {
        throw assetsMissing()
    }

    public nonisolated(nonsending) final func tokenCount(for tools: [any Tool]) async throws -> Int {
        throw assetsMissing()
    }

    public nonisolated(nonsending) final func tokenCount(for schema: GenerationSchema) async throws -> Int {
        throw assetsMissing()
    }

    public nonisolated(nonsending) final func tokenCount(
        for transcriptEntries: some Collection<Transcript.Entry>
    ) async throws -> Int {
        throw assetsMissing()
    }
}

extension SystemLanguageModel.Availability.UnavailableReason: Hashable {}

extension SystemLanguageModel: nonisolated Observable {}

extension SystemLanguageModel: LanguageModel {
    public final var capabilities: LanguageModelCapabilities {
        LanguageModelCapabilities([.guidedGeneration, .toolCalling])
    }

    public final var executorConfiguration: Executor.Configuration {
        Executor.Configuration()
    }

    public struct Executor: LanguageModelExecutor {
        public typealias Model = SystemLanguageModel

        public struct Configuration: Hashable & Sendable {
            public static func == (a: Configuration, b: Configuration) -> Bool {
                true
            }

            public func hash(into hasher: inout Hasher) {
                hasher.combine(0)
            }

            public var hashValue: Int {
                var hasher = Hasher()
                hash(into: &hasher)
                return hasher.finalize()
            }
        }

        public init(configuration: Configuration) {}

        public func prewarm(model: Model, transcript: Transcript) {}

        public nonisolated(nonsending) func respond(
            to request: LanguageModelExecutorGenerationRequest, model: SystemLanguageModel,
            streamingInto channel: LanguageModelExecutorGenerationChannel
        ) async throws {
            throw assetsMissing()
        }
    }
}

/// What a request to one of Apple's models meets on a phone that has none of them.
func assetsMissing() -> LanguageModelSession.GenerationError {
    .assetsUnavailable(
        .init(debugDescription: "The on-device language model is not available: this device is not eligible."))
}
