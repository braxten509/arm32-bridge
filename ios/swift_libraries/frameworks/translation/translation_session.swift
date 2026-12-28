// Translating text: no language is installed on this phone and none can be downloaded, and every call says so.
//
// Used by apps that translate chat or content; SwiftUI's library beside this one hands them a session.
// Uses Foundation, and NaturalLanguage to name a text's language.
//
// Main parts, in order: which languages there are, the errors, the session and its values, and the attribute.

import Foundation
import NaturalLanguage

public class LanguageAvailability {
    public enum Status: Equatable, Sendable {
        case installed
        case supported
        case unsupported
    }

    /// The languages Apple's translation knows.
    private static let known = [
        "ar", "de", "en-GB", "en-US", "es-ES", "fr-FR", "hi", "id", "it", "ja", "ko", "nl", "pl", "pt-BR", "ru",
        "th", "tr", "uk", "vi", "zh-Hans", "zh-Hant",
    ]

    public var supportedLanguages: [Locale.Language] {
        get async { Self.known.map { Locale.Language(identifier: $0) } }
    }

    public var preferredStrategy: TranslationSession.Strategy { strategy }
    private let strategy: TranslationSession.Strategy

    public init() { strategy = .lowLatency }

    public init(preferredStrategy: TranslationSession.Strategy) { strategy = preferredStrategy }

    public func status(from source: Locale.Language, to target: Locale.Language?) async -> Status {
        let codes = Set(Self.known.compactMap { Locale.Language(identifier: $0).languageCode?.identifier })
        guard let from = source.languageCode?.identifier, codes.contains(from) else { return .unsupported }
        guard let into = (target ?? Locale.current.language).languageCode?.identifier,
            codes.contains(into), into != from
        else { return .unsupported }
        return .supported
    }

    public func status(for text: String, to target: Locale.Language?) async throws -> Status {
        if text.isEmpty { throw TranslationError.nothingToTranslate }
        guard let language = NLLanguageRecognizer.dominantLanguage(for: text) else {
            throw TranslationError.unableToIdentifyLanguage
        }
        return await status(from: Locale.Language(identifier: language.rawValue), to: target)
    }
}

extension LanguageAvailability.Status: Hashable {}

public struct TranslationError: LocalizedError {
    let reason: String

    public static let unsupportedSourceLanguage = TranslationError(reason: "The source language is not supported.")
    public static let unsupportedTargetLanguage = TranslationError(reason: "The target language is not supported.")
    public static let unsupportedLanguagePairing = TranslationError(reason: "The language pair is not supported.")
    public static let unableToIdentifyLanguage = TranslationError(reason: "The language could not be identified.")
    public static let nothingToTranslate = TranslationError(reason: "There is nothing to translate.")
    public static let alreadyCancelled = TranslationError(reason: "The session was already cancelled.")
    public static let notInstalled = TranslationError(reason: "The languages are not installed.")
    public static let internalError = TranslationError(reason: "An internal error occurred.")

    public static func ~= (match: TranslationError, error: any Error) -> Bool {
        (error as? TranslationError)?.reason == match.reason
    }

    public var errorDescription: String? { "Unable to Translate" }

    public var failureReason: String? { reason }
}

public class TranslationSession {
    public struct Strategy: Equatable {
        let name: String

        public static let highFidelity = Strategy(name: "highFidelity")
        public static let lowLatency = Strategy(name: "lowLatency")
    }

    public struct Request {
        public var sourceText: String
        public var attributedSourceText: AttributedString?
        public var clientIdentifier: String?

        public init(sourceText: String, clientIdentifier: String? = nil) {
            self.sourceText = sourceText
            self.clientIdentifier = clientIdentifier
        }

        public init(sourceText: AttributedString, clientIdentifier: String? = nil) {
            self.sourceText = String(sourceText.characters)
            attributedSourceText = sourceText
            self.clientIdentifier = clientIdentifier
        }
    }

    public struct Response: Sendable {
        public let sourceLanguage: Locale.Language
        public let targetLanguage: Locale.Language
        public let sourceText: String
        public let targetText: String
        public let attributedSourceText: AttributedString?
        public let attributedTargetText: AttributedString?
        public let clientIdentifier: String?

        public init(
            sourceLanguage: Locale.Language, targetLanguage: Locale.Language, sourceText: String, targetText: String,
            clientIdentifier: String? = nil
        ) {
            self.sourceLanguage = sourceLanguage
            self.targetLanguage = targetLanguage
            self.sourceText = sourceText
            self.targetText = targetText
            attributedSourceText = nil
            attributedTargetText = nil
            self.clientIdentifier = clientIdentifier
        }

        public init(
            sourceLanguage: Locale.Language, targetLanguage: Locale.Language, sourceAttributedText: AttributedString,
            targetAttributedText: AttributedString, clientIdentifier: String? = nil
        ) {
            self.sourceLanguage = sourceLanguage
            self.targetLanguage = targetLanguage
            sourceText = String(sourceAttributedText.characters)
            targetText = String(targetAttributedText.characters)
            attributedSourceText = sourceAttributedText
            attributedTargetText = targetAttributedText
            self.clientIdentifier = clientIdentifier
        }
    }

    /// The answers to a batch: the first step throws, as no answer can be made.
    public struct BatchResponse: AsyncSequence {
        public typealias Element = TranslationSession.Response

        let failure: TranslationError?

        public func makeAsyncIterator() -> AsyncIterator { AsyncIterator(failure: failure) }

        public struct AsyncIterator: AsyncIteratorProtocol {
            var failure: TranslationError?

            public mutating func next() async throws -> BatchResponse.Element? {
                guard let thrown = failure else { return nil }
                failure = nil
                throw thrown
            }
        }
    }

    public struct Configuration: Equatable {
        public var source: Locale.Language?
        public var target: Locale.Language?
        public var version: Int { times }
        public var preferredStrategy: Strategy
        private var times = 0

        public mutating func invalidate() { times += 1 }

        public init(source: Locale.Language? = nil, target: Locale.Language? = nil) {
            self.source = source
            self.target = target
            preferredStrategy = .lowLatency
        }

        public init(source: Locale.Language? = nil, target: Locale.Language? = nil, preferredStrategy: Strategy) {
            self.source = source
            self.target = target
            self.preferredStrategy = preferredStrategy
        }
    }

    final public let sourceLanguage: Locale.Language?
    final public let targetLanguage: Locale.Language?
    private let strategy: Strategy
    private var cancelled = false

    public var canRequestDownloads: Bool { false }

    public var isReady: Bool {
        get async { false }
    }

    public var preferredStrategy: Strategy { strategy }

    convenience public init(installedSource source: Locale.Language, target: Locale.Language?) {
        self.init(source: source, target: target, strategy: .lowLatency)
    }

    convenience public init(
        installedSource source: Locale.Language, target: Locale.Language?, preferredStrategy: Strategy
    ) {
        self.init(source: source, target: target, strategy: preferredStrategy)
    }

    init(source: Locale.Language?, target: Locale.Language?, strategy: Strategy) {
        sourceLanguage = source
        targetLanguage = target
        self.strategy = strategy
    }

    /// For SwiftUI's library: the session of a `translationTask`.
    public static func _gamebridgeSession(_ configuration: Configuration) -> TranslationSession {
        TranslationSession(
            source: configuration.source, target: configuration.target, strategy: configuration.preferredStrategy)
    }

    private func failure(for text: String?) -> TranslationError {
        if cancelled { return .alreadyCancelled }
        if text?.isEmpty == true { return .nothingToTranslate }
        return .notInstalled
    }

    public func translate(_ string: String) async throws -> Response { throw failure(for: string) }

    public func translate(_ string: AttributedString) async throws -> Response {
        throw failure(for: String(string.characters))
    }

    public func translate(batch: [Request]) -> BatchResponse {
        BatchResponse(failure: batch.isEmpty ? nil : failure(for: nil))
    }

    public func translations(from batch: [Request]) async throws -> [Response] {
        if batch.isEmpty { return [] }
        throw failure(for: nil)
    }

    public func prepareTranslation() async throws { throw failure(for: nil) }

    public func cancel() { cancelled = true }
}

extension AttributeScopes {
    public struct TranslationAttributes: AttributeScope {
        public let skipsTranslation: SkipTranslationAttribute
    }

    public var translation: TranslationAttributes.Type { TranslationAttributes.self }
}

extension AttributeScopes.TranslationAttributes {
    @frozen public enum SkipTranslationAttribute: AttributedStringKey {
        public typealias Value = Bool
        public static let name: String = "Translation.SkipsTranslation"
    }
}

extension AttributeDynamicLookup {
    public subscript<T: AttributedStringKey>(
        dynamicMember keyPath: KeyPath<AttributeScopes.TranslationAttributes, T>
    ) -> T {
        self[T.self]
    }
}

extension AttributeScopes.TranslationAttributes.SkipTranslationAttribute: Sendable {}
extension AttributeScopes.TranslationAttributes.SkipTranslationAttribute: BitwiseCopyable {}
