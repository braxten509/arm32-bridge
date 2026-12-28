// Adapters for the phone's model and Apple's server model, neither of which this phone has.
//
// Used by apps that carry an adapter or ask for the server model.
// Uses the executor protocol and model errors.
//
// Main parts, in order: the adapter and its errors, the system model's error, then the server model.

import Foundation
import Observation

extension SystemLanguageModel {
    public struct Adapter {
        public var creatorDefinedMetadata: [String: Any] {
            [:]
        }

        public enum AssetError: Swift.Error, LocalizedError {
            case invalidAsset(Context)
            case invalidAdapterName(Context)
            case compatibleAdapterNotFound(Context)

            public struct Context: Sendable {
                public let debugDescription: String

                public init(debugDescription: String) {
                    self.debugDescription = debugDescription
                }
            }

            public var errorDescription: String? {
                switch self {
                case .invalidAsset(let context), .invalidAdapterName(let context),
                    .compatibleAdapterNotFound(let context):
                    context.debugDescription
                }
            }

            public var recoverySuggestion: String? {
                nil
            }
        }

        public init(fileURL: URL) throws {
            guard FileManager.default.fileExists(atPath: fileURL.path) else {
                throw AssetError.invalidAsset(.init(debugDescription: "There is no adapter at that place."))
            }
        }

        public init(name: String) throws {
            throw AssetError.compatibleAdapterNotFound(
                .init(debugDescription: "No adapter named \(name) fits this device."))
        }

        @concurrent public func compile() async throws {
            throw assetsMissing()
        }

        @usableFromInline
        @_silgen_name("$s16FoundationModels19SystemLanguageModelC7AdapterV12isCompatibleySb16BackgroundAssets9AssetPackVFZ")
        internal static func isCompatible(_: OpaquePointer?) -> Bool {
            false
        }

        public static func compatibleAdapterIdentifiers(name: String) -> [String] {
            []
        }

        public static func removeObsoleteAdapters() throws {}
    }

    public enum Error: LocalizedError {
        case assetsUnavailable(AssetsUnavailable)

        public struct AssetsUnavailable: Sendable {
            public var debugDescription: String

            public init(debugDescription: String) {
                self.debugDescription = debugDescription
            }
        }

        public var errorDescription: String? {
            "The model's assets are not available."
        }
    }
}

extension SystemLanguageModel.Error: CustomDebugStringConvertible {
    public var debugDescription: String {
        switch self {
        case .assetsUnavailable(let detail): detail.debugDescription
        }
    }
}

final public class PrivateCloudComputeLanguageModel: Sendable {
    @frozen public enum Availability: Equatable, Sendable {
        case available
        case unavailable(UnavailableReason)

        public enum UnavailableReason: Equatable, Sendable {
            case deviceNotEligible
            case systemNotReady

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
                case .systemNotReady: 1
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

    public struct QuotaUsage: Sendable {
        public struct LimitIncreaseSuggestion: Sendable {
            public func show() {}
        }

        public enum Status: Sendable {
            public struct BelowLimit: Sendable {
                public var isApproachingLimit: Bool
            }

            public struct LimitReached: Sendable {}

            case belowLimit(BelowLimit)
            case limitReached(LimitReached)
        }

        public var status: Status
        public var limitIncreaseSuggestion: LimitIncreaseSuggestion?
        public var resetDate: Date?

        public var isLimitReached: Bool {
            if case .limitReached = status { return true }
            return false
        }
    }

    public enum Error: Swift.Error, LocalizedError {
        case networkFailure(NetworkFailure)
        case quotaLimitReached(QuotaLimitReached)
        case serviceUnavailable(ServiceUnavailable)

        public struct NetworkFailure: Sendable {
            public var debugDescription: String

            public init(debugDescription: String) {
                self.debugDescription = debugDescription
            }
        }

        public struct QuotaLimitReached: Sendable {
            public var limitIncreaseSuggestion: QuotaUsage.LimitIncreaseSuggestion?
            public var resetDate: Date?
            public var debugDescription: String

            public init(
                limitIncreaseSuggestion: QuotaUsage.LimitIncreaseSuggestion? = nil, resetDate: Date? = nil,
                debugDescription: String
            ) {
                self.limitIncreaseSuggestion = limitIncreaseSuggestion
                self.resetDate = resetDate
                self.debugDescription = debugDescription
            }
        }

        public struct ServiceUnavailable: Sendable {
            public var debugDescription: String

            public init(debugDescription: String) {
                self.debugDescription = debugDescription
            }
        }

        public var errorDescription: String? {
            switch self {
            case .networkFailure: "The server model could not be reached."
            case .quotaLimitReached: "The server model's limit is reached."
            case .serviceUnavailable: "The server model is not available."
            }
        }
    }

    public convenience init() {
        self.init(plain: ())
    }

    private init(plain: Void) {}

    public final var availability: Availability {
        .unavailable(.deviceNotEligible)
    }

    public final var quotaUsage: QuotaUsage {
        QuotaUsage(status: .belowLimit(.init(isApproachingLimit: false)), limitIncreaseSuggestion: nil, resetDate: nil)
    }

    public final var isAvailable: Bool {
        false
    }

    public nonisolated(nonsending) final var contextSize: Int {
        get async throws {
            throw Error.serviceUnavailable(.init(debugDescription: "This device is not eligible."))
        }
    }

    public nonisolated(nonsending) final var supportedLanguages: Set<Locale.Language> {
        get async throws {
            []
        }
    }

    public nonisolated(nonsending) final func supportsLocale(_ locale: Locale = Locale.current) async throws -> Bool {
        false
    }
}

extension PrivateCloudComputeLanguageModel.Error: CustomDebugStringConvertible {
    public var debugDescription: String {
        switch self {
        case .networkFailure(let detail): detail.debugDescription
        case .quotaLimitReached(let detail): detail.debugDescription
        case .serviceUnavailable(let detail): detail.debugDescription
        }
    }
}

extension PrivateCloudComputeLanguageModel.Availability.UnavailableReason: Hashable {}

extension PrivateCloudComputeLanguageModel: nonisolated Observable {}

extension PrivateCloudComputeLanguageModel: LanguageModel {
    public final var capabilities: LanguageModelCapabilities {
        LanguageModelCapabilities([.guidedGeneration, .reasoning, .toolCalling, .vision])
    }

    public final var executorConfiguration: Executor.Configuration {
        Executor.Configuration()
    }

    public struct Executor: LanguageModelExecutor {
        public typealias Model = PrivateCloudComputeLanguageModel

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
            to request: LanguageModelExecutorGenerationRequest, model: PrivateCloudComputeLanguageModel,
            streamingInto channel: LanguageModelExecutorGenerationChannel
        ) async throws {
            throw PrivateCloudComputeLanguageModel.Error.serviceUnavailable(
                .init(debugDescription: "This device is not eligible."))
        }
    }
}
