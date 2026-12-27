// How to speak of a person, and how text should follow a number or a person.
//
// Used by: the attribute `inflect`, `LocalizationOptions.concepts` and `AttributedString.inflected`.
// Uses: Morphology, Codable, NSTermOfAddress and NSInflectionRule as the Objective-C forms.
// Main parts, in order: TermOfAddress, InflectionConcept and InflectionRule, each with its coding and Objective-C form.

/// The words a person is spoken of with.
public struct TermOfAddress : Sendable, Equatable, Hashable {
    enum _TermOfAddress : Sendable, Equatable, Hashable {
        case neutral, feminine, masculine, currentUser
        case localized(Locale.Language, [Morphology.Pronoun])
    }

    let _termOfAddress: _TermOfAddress

    public var language: Locale.Language? {
        if case .localized(let language, _) = _termOfAddress { return language }
        return nil
    }

    public var pronouns: [Morphology.Pronoun] {
        if case .localized(_, let pronouns) = _termOfAddress { return pronouns }
        return []
    }

    public static let neutral = TermOfAddress(_termOfAddress: .neutral)
    public static let feminine = TermOfAddress(_termOfAddress: .feminine)
    public static let masculine = TermOfAddress(_termOfAddress: .masculine)
    public static let currentUser = TermOfAddress(_termOfAddress: .currentUser)

    public static func localized(language: Locale.Language, pronouns: [Morphology.Pronoun]) -> TermOfAddress {
        TermOfAddress(_termOfAddress: .localized(language, pronouns))
    }

    /// The gender whose words are used; nothing for a person's own pronouns.
    var gender: Morphology.GrammaticalGender? {
        switch _termOfAddress {
        case .neutral, .currentUser: .neuter
        case .feminine: .feminine
        case .masculine: .masculine
        case .localized: nil
        }
    }
}

extension TermOfAddress : Codable {
    private enum CodingKeys : String, CodingKey {
        case termOfAddress, user, language, pronouns
    }

    public init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        if let gender = try values.decodeIfPresent(Morphology.GrammaticalGender.self, forKey: .termOfAddress) {
            switch gender {
            case .neuter: self = .neutral
            case .feminine: self = .feminine
            case .masculine: self = .masculine
            }
        } else if try values.decodeIfPresent(Bool.self, forKey: .user) == true {
            self = .currentUser
        } else {
            let language = try values.decode(String.self, forKey: .language)
            let pronouns = try values.decode([Morphology.Pronoun].self, forKey: .pronouns)
            self = .localized(language: Locale.Language(identifier: language), pronouns: pronouns)
        }
    }

    public func encode(to encoder: Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        switch _termOfAddress {
        case .neutral: try values.encode(Morphology.GrammaticalGender.neuter, forKey: .termOfAddress)
        case .feminine: try values.encode(Morphology.GrammaticalGender.feminine, forKey: .termOfAddress)
        case .masculine: try values.encode(Morphology.GrammaticalGender.masculine, forKey: .termOfAddress)
        case .currentUser: try values.encode(true, forKey: .user)
        case .localized(let language, let pronouns):
            try values.encode(language.minimalIdentifier, forKey: .language)
            try values.encode(pronouns, forKey: .pronouns)
        }
    }
}

extension TermOfAddress : _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __NSTermOfAddress

    public func _bridgeToObjectiveC() -> __NSTermOfAddress {
        switch _termOfAddress {
        case .neutral: return __NSTermOfAddress.neutral()
        case .feminine: return __NSTermOfAddress.feminine()
        case .masculine: return __NSTermOfAddress.masculine()
        case .currentUser: return __NSTermOfAddress.currentUser()
        case .localized(let language, let pronouns):
            return __NSTermOfAddress.localized(
                forLanguageIdentifier: language.minimalIdentifier, with: pronouns.map { $0._bridgeToObjectiveC() })
        }
    }

    public static func _forceBridgeFromObjectiveC(_ termOfAddress: __NSTermOfAddress, result: inout TermOfAddress?) {
        result = _unconditionallyBridgeFromObjectiveC(termOfAddress)
    }

    public static func _conditionallyBridgeFromObjectiveC(
        _ termOfAddress: __NSTermOfAddress, result: inout TermOfAddress?
    ) -> Bool {
        _forceBridgeFromObjectiveC(termOfAddress, result: &result)
        return true
    }

    public static func _unconditionallyBridgeFromObjectiveC(_ termOfAddress: __NSTermOfAddress?) -> TermOfAddress {
        guard let termOfAddress else { return .neutral }
        if let language = termOfAddress.languageIdentifier {
            let pronouns = (termOfAddress.pronouns ?? []).map {
                Morphology.Pronoun._unconditionallyBridgeFromObjectiveC($0)
            }
            return .localized(language: Locale.Language(identifier: language), pronouns: pronouns)
        }
        for known in [
            TermOfAddress.feminine, .masculine, .currentUser
        ] where known._bridgeToObjectiveC().isEqual(termOfAddress) {
            return known
        }
        return .neutral
    }
}

/// Something that words in a text can follow.
public enum InflectionConcept : Sendable, Hashable, Equatable, Codable {
    case termsOfAddress([TermOfAddress])
    case localizedPhrase(String)
}

/// How a marked piece of text changes its words.
public enum InflectionRule : Sendable {
    /// After the numbers and people in the text.
    case automatic
    /// To exactly this grammar.
    case explicit(Morphology)

    public init(morphology: Morphology) { self = .explicit(morphology) }
}

extension InflectionRule : Hashable {}

extension InflectionRule : Codable {
    public init(from decoder: Decoder) throws {
        if let isAutomatic = try? decoder.singleValueContainer().decode(Bool.self), isAutomatic {
            self = .automatic
        } else {
            self = .explicit(try Morphology(from: decoder))
        }
    }

    public func encode(to encoder: Encoder) throws {
        switch self {
        case .automatic:
            var value = encoder.singleValueContainer()
            try value.encode(true)
        case .explicit(let morphology): try morphology.encode(to: encoder)
        }
    }
}

extension InflectionRule {
    public static func canInflect(language: String) -> Bool {
        let code = Locale(identifier: language).languageCode ?? language
        return ["en", "es", "fr", "de", "it", "pt", "hi", "ko"].contains(code)
    }

    public static var canInflectPreferredLocalization: Bool {
        canInflect(language: Bundle.main.preferredLocalizations.first ?? "en")
    }
}

extension InflectionRule : _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __NSInflectionRule

    public func _bridgeToObjectiveC() -> __NSInflectionRule {
        switch self {
        case .automatic: __NSInflectionRule.automatic
        case .explicit(let morphology): __NSInflectionRuleExplicit(morphology: morphology._bridgeToObjectiveC())
        }
    }

    public static func _forceBridgeFromObjectiveC(_ rule: __NSInflectionRule, result: inout InflectionRule?) {
        result = _unconditionallyBridgeFromObjectiveC(rule)
    }

    public static func _conditionallyBridgeFromObjectiveC(
        _ rule: __NSInflectionRule, result: inout InflectionRule?
    ) -> Bool {
        _forceBridgeFromObjectiveC(rule, result: &result)
        return true
    }

    public static func _unconditionallyBridgeFromObjectiveC(_ rule: __NSInflectionRule?) -> InflectionRule {
        guard let explicit = rule as? __NSInflectionRuleExplicit else { return .automatic }
        return .explicit(._unconditionallyBridgeFromObjectiveC(explicit.morphology))
    }
}
