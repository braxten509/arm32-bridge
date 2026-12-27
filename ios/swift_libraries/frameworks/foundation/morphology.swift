// The grammar of a word: gender, number, part of speech and so on, with a person's own pronouns.
//
// Used by: the attributes `morphology` and `inflect`, the word forms of localized text, and terms of address.
// Uses: Codable, NSMorphology and its relatives as the Objective-C form.
// Main parts, in order: Morphology and its kinds, the names each kind is saved under, Codable, custom pronouns,
// pronouns, and turning all of them into their Objective-C objects and back.

public struct Morphology : Sendable {
    public init() {}

    public enum GrammaticalGender : Int, Hashable, Sendable {
        case feminine = 1, masculine, neuter
    }

    public var grammaticalGender: GrammaticalGender?

    public enum PartOfSpeech : Int, Hashable, Sendable {
        case determiner = 1, pronoun, letter, adverb, particle, adjective, adposition, verb, noun, conjunction, numeral
        case interjection, preposition, abbreviation
    }

    public var partOfSpeech: PartOfSpeech?

    public enum GrammaticalNumber : Int, Hashable, Sendable {
        case singular = 1, zero, plural, pluralTwo, pluralFew, pluralMany
    }

    public var number: GrammaticalNumber?

    /// A person's own pronouns, by language.
    var customPronouns: [String : _CustomPronoun] = [:]

    public enum GrammaticalCase : Int, Hashable, Sendable {
        case nominative = 1, accusative, dative, genitive, prepositional, ablative, adessive, allative, elative,
        illative
        case essive, inessive, locative, translative, instrumental
    }

    public var grammaticalCase: GrammaticalCase?

    public enum GrammaticalPerson : Int, Hashable, Sendable {
        case first = 1, second, third
    }

    public var grammaticalPerson: GrammaticalPerson?

    public enum PronounType : Int, Hashable, Sendable {
        case personal = 1, reflexive, possessive
    }

    public var pronounType: PronounType?

    public enum Determination : Int, Hashable, Sendable {
        case independent = 1, dependent
    }

    public var determination: Determination?

    public enum Definiteness : Int, Hashable, Sendable {
        case indefinite = 1, definite
    }

    public var definiteness: Definiteness?
}

extension Morphology : Hashable {}

/// A kind of grammar that is saved under a word.
private protocol NamedGrammar : RawRepresentable, Codable where RawValue == Int {
    /// The words for the raw values 1, 2, 3 and so on.
    static var names: [String] { get }
}

extension NamedGrammar {
    static func read(_ decoder: Decoder) throws -> Self {
        let name = try decoder.singleValueContainer().decode(String.self)
        guard let place = names.firstIndex(of: name), let value = Self(rawValue: place + 1) else {
            throw CocoaError(.coderInvalidValue)
        }
        return value
    }

    func write(_ encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(Self.names[rawValue - 1])
    }
}

extension Morphology.GrammaticalGender : Codable, NamedGrammar {
    public init(from decoder: Decoder) throws { self = try Self.read(decoder) }
    public func encode(to encoder: Encoder) throws { try write(encoder) }
    static let names = ["feminine", "masculine", "neuter"]
}

extension Morphology.PartOfSpeech : Codable, NamedGrammar {
    public init(from decoder: Decoder) throws { self = try Self.read(decoder) }
    public func encode(to encoder: Encoder) throws { try write(encoder) }
    static let names = [
        "determiner", "pronoun", "letter", "adverb", "particle", "adjective", "adposition", "verb", "noun",
        "conjunction",
        "numeral", "interjection", "preposition", "abbreviation",
    ]
}

extension Morphology.GrammaticalNumber : Codable, NamedGrammar {
    public init(from decoder: Decoder) throws { self = try Self.read(decoder) }
    public func encode(to encoder: Encoder) throws { try write(encoder) }
    static let names = ["one", "zero", "other", "two", "few", "many"]
}

extension Morphology.GrammaticalCase : Codable, NamedGrammar {
    public init(from decoder: Decoder) throws { self = try Self.read(decoder) }
    public func encode(to encoder: Encoder) throws { try write(encoder) }
    static let names = [
        "nominative", "accusative", "dative", "genitive", "prepositional", "ablative", "adessive", "allative",
        "elative",
        "illative", "essive", "inessive", "locative", "translative", "instrumental",
    ]
}

extension Morphology.GrammaticalPerson : Codable, NamedGrammar {
    public init(from decoder: Decoder) throws { self = try Self.read(decoder) }
    public func encode(to encoder: Encoder) throws { try write(encoder) }
    static let names = ["first", "second", "third"]
}

extension Morphology.PronounType : Codable, NamedGrammar {
    public init(from decoder: Decoder) throws { self = try Self.read(decoder) }
    public func encode(to encoder: Encoder) throws { try write(encoder) }
    static let names = ["personal", "reflexive", "possessive"]
}

extension Morphology.Determination : Codable, NamedGrammar {
    public init(from decoder: Decoder) throws { self = try Self.read(decoder) }
    public func encode(to encoder: Encoder) throws { try write(encoder) }
    static let names = ["independent", "dependent"]
}

extension Morphology.Definiteness : Codable, NamedGrammar {
    public init(from decoder: Decoder) throws { self = try Self.read(decoder) }
    public func encode(to encoder: Encoder) throws { try write(encoder) }
    static let names = ["indefinite", "definite"]
}

extension Morphology : Codable {
    private enum CodingKeys : String, CodingKey {
        case grammaticalGender, partOfSpeech, number, customPronouns, grammaticalCase, grammaticalPerson, pronounType
        case determination, definiteness
    }

    public init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        grammaticalGender = try values.decodeIfPresent(GrammaticalGender.self, forKey: .grammaticalGender)
        partOfSpeech = try values.decodeIfPresent(PartOfSpeech.self, forKey: .partOfSpeech)
        number = try values.decodeIfPresent(GrammaticalNumber.self, forKey: .number)
        customPronouns = try values.decodeIfPresent([String : _CustomPronoun].self, forKey: .customPronouns) ?? [:]
        grammaticalCase = try values.decodeIfPresent(GrammaticalCase.self, forKey: .grammaticalCase)
        grammaticalPerson = try values.decodeIfPresent(GrammaticalPerson.self, forKey: .grammaticalPerson)
        pronounType = try values.decodeIfPresent(PronounType.self, forKey: .pronounType)
        determination = try values.decodeIfPresent(Determination.self, forKey: .determination)
        definiteness = try values.decodeIfPresent(Definiteness.self, forKey: .definiteness)
    }

    public func encode(to encoder: Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encodeIfPresent(grammaticalGender, forKey: .grammaticalGender)
        try values.encodeIfPresent(partOfSpeech, forKey: .partOfSpeech)
        try values.encodeIfPresent(number, forKey: .number)
        if !customPronouns.isEmpty { try values.encode(customPronouns, forKey: .customPronouns) }
        try values.encodeIfPresent(grammaticalCase, forKey: .grammaticalCase)
        try values.encodeIfPresent(grammaticalPerson, forKey: .grammaticalPerson)
        try values.encodeIfPresent(pronounType, forKey: .pronounType)
        try values.encodeIfPresent(determination, forKey: .determination)
        try values.encodeIfPresent(definiteness, forKey: .definiteness)
    }
}

extension Morphology {
    /// The forms of a person's own pronoun.
    struct _CustomPronoun : Codable, Hashable, Sendable {
        var subjectForm: String?
        var objectForm: String?
        var possessiveForm: String?
        var possessiveAdjectiveForm: String?
        var reflexiveForm: String?
    }

    /// A pronoun that a person chose, in all its forms. English is the one language that has them.
    public struct CustomPronoun : Sendable, Codable, Hashable {
        var _pronoun = _CustomPronoun()

        public init() {}

        init(_ pronoun: _CustomPronoun) { _pronoun = pronoun }

        public static func isSupported(forLanguage language: String) -> Bool {
            Locale(identifier: language).languageCode == "en"
        }

        public static func requiredKeys(forLanguage language: String) -> [PartialKeyPath<Morphology.CustomPronoun>] {
            guard isSupported(forLanguage: language) else { return [] }
            return [\.subjectForm, \.objectForm, \.possessiveForm, \.possessiveAdjectiveForm, \.reflexiveForm]
        }

        public var subjectForm: String? {
            get { _pronoun.subjectForm }
            set { _pronoun.subjectForm = newValue }
        }

        public var objectForm: String? {
            get { _pronoun.objectForm }
            set { _pronoun.objectForm = newValue }
        }

        public var possessiveForm: String? {
            get { _pronoun.possessiveForm }
            set { _pronoun.possessiveForm = newValue }
        }

        public var possessiveAdjectiveForm: String? {
            get { _pronoun.possessiveAdjectiveForm }
            set { _pronoun.possessiveAdjectiveForm = newValue }
        }

        public var reflexiveForm: String? {
            get { _pronoun.reflexiveForm }
            set { _pronoun.reflexiveForm = newValue }
        }

        public init(from decoder: Decoder) throws { _pronoun = try _CustomPronoun(from: decoder) }

        public func encode(to encoder: Encoder) throws { try _pronoun.encode(to: encoder) }

        /// The first form that is missing, by its name.
        var missingForm: String? {
            let forms = [
                ("subjectForm", subjectForm), ("objectForm", objectForm), ("possessiveForm", possessiveForm),
                ("possessiveAdjectiveForm", possessiveAdjectiveForm), ("reflexiveForm", reflexiveForm),
            ]
            return forms.first { $0.1 == nil }?.0
        }
    }

    public func customPronoun(forLanguage language: String) -> CustomPronoun? {
        customPronouns[language].map { CustomPronoun($0) }
    }

    public mutating func setCustomPronoun(_ pronoun: CustomPronoun?, forLanguage language: String) throws {
        if let pronoun {
            guard CustomPronoun.isSupported(forLanguage: language) else { throw Self.invalid("self") }
            if let missing = pronoun.missingForm { throw Self.invalid(missing) }
        }
        customPronouns[language] = pronoun?._pronoun
    }

    private static func invalid(_ value: String) -> Error {
        CocoaError(CocoaError.Code(rawValue: 1024), userInfo: ["NSInvalidValue": value])
    }

    /// A pronoun with its grammar and, for owned things, the grammar of the thing.
    public struct Pronoun : Sendable, Equatable, Hashable, Codable {
        public var pronoun: String
        public var morphology: Morphology
        public var dependentMorphology: Morphology?

        public init(pronoun: String, morphology: Morphology, dependentMorphology: Morphology? = nil) {
            self.pronoun = pronoun
            self.morphology = morphology
            self.dependentMorphology = dependentMorphology
        }
    }

    /// Whether nothing is said about the word.
    public var isUnspecified: Bool { self == Morphology() }

    /// What the person using the phone chose; the bridge has no such setting.
    public static let user = Morphology()
}

extension Morphology.CustomPronoun : _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __NSMorphologyCustomPronoun

    public func _bridgeToObjectiveC() -> __NSMorphologyCustomPronoun {
        let made = __NSMorphologyCustomPronoun()
        made.subjectForm = subjectForm
        made.objectForm = objectForm
        made.possessiveForm = possessiveForm
        made.possessiveAdjectiveForm = possessiveAdjectiveForm
        made.reflexiveForm = reflexiveForm
        return made
    }

    public static func _forceBridgeFromObjectiveC(
        _ morphology: __NSMorphologyCustomPronoun, result: inout Morphology.CustomPronoun?
    ) {
        result = _unconditionallyBridgeFromObjectiveC(morphology)
    }

    public static func _conditionallyBridgeFromObjectiveC(
        _ morphology: __NSMorphologyCustomPronoun, result: inout Morphology.CustomPronoun?
    ) -> Bool {
        _forceBridgeFromObjectiveC(morphology, result: &result)
        return true
    }

    public static func _unconditionallyBridgeFromObjectiveC(
        _ morphology: __NSMorphologyCustomPronoun?
    ) -> Morphology.CustomPronoun {
        var made = Morphology.CustomPronoun()
        made.subjectForm = morphology?.subjectForm
        made.objectForm = morphology?.objectForm
        made.possessiveForm = morphology?.possessiveForm
        made.possessiveAdjectiveForm = morphology?.possessiveAdjectiveForm
        made.reflexiveForm = morphology?.reflexiveForm
        return made
    }
}

extension Morphology.Pronoun : _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __NSMorphologyPronoun

    public func _bridgeToObjectiveC() -> __NSMorphologyPronoun {
        __NSMorphologyPronoun(
            pronoun: pronoun, morphology: morphology._bridgeToObjectiveC(),
            dependentMorphology: dependentMorphology?._bridgeToObjectiveC())
    }

    public static func _forceBridgeFromObjectiveC(_ pronoun: __NSMorphologyPronoun, result: inout Morphology.Pronoun?) {
        result = _unconditionallyBridgeFromObjectiveC(pronoun)
    }

    public static func _conditionallyBridgeFromObjectiveC(
        _ pronoun: __NSMorphologyPronoun, result: inout Morphology.Pronoun?
    ) -> Bool {
        _forceBridgeFromObjectiveC(pronoun, result: &result)
        return true
    }

    public static func _unconditionallyBridgeFromObjectiveC(_ pronoun: __NSMorphologyPronoun?) -> Morphology.Pronoun {
        Morphology.Pronoun(
            pronoun: pronoun?.pronoun ?? "", morphology: ._unconditionallyBridgeFromObjectiveC(pronoun?.morphology),
            dependentMorphology: (pronoun?.dependentMorphology).map { ._unconditionallyBridgeFromObjectiveC($0) })
    }
}

extension Morphology : _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __NSMorphology

    public func _bridgeToObjectiveC() -> __NSMorphology {
        let made = __NSMorphology()
        made.grammaticalGender = NSGrammaticalGender(rawValue: grammaticalGender?.rawValue ?? 0)!
        made.partOfSpeech = NSGrammaticalPartOfSpeech(rawValue: partOfSpeech?.rawValue ?? 0)!
        made.number = NSGrammaticalNumber(rawValue: number?.rawValue ?? 0)!
        made.grammaticalCase = NSGrammaticalCase(rawValue: grammaticalCase?.rawValue ?? 0)!
        made.determination = NSGrammaticalDetermination(rawValue: determination?.rawValue ?? 0)!
        made.grammaticalPerson = NSGrammaticalPerson(rawValue: grammaticalPerson?.rawValue ?? 0)!
        made.pronounType = NSGrammaticalPronounType(rawValue: pronounType?.rawValue ?? 0)!
        made.definiteness = NSGrammaticalDefiniteness(rawValue: definiteness?.rawValue ?? 0)!
        for (language, pronoun) in customPronouns {
            try? made.setCustomPronoun(CustomPronoun(pronoun)._bridgeToObjectiveC(), forLanguage: language)
        }
        return made
    }

    public static func _forceBridgeFromObjectiveC(_ morphology: __NSMorphology, result: inout Morphology?) {
        result = _unconditionallyBridgeFromObjectiveC(morphology)
    }

    public static func _conditionallyBridgeFromObjectiveC(
        _ morphology: __NSMorphology, result: inout Morphology?
    ) -> Bool {
        _forceBridgeFromObjectiveC(morphology, result: &result)
        return true
    }

    public static func _unconditionallyBridgeFromObjectiveC(_ morphology: __NSMorphology?) -> Morphology {
        var made = Morphology()
        guard let morphology else { return made }
        made.grammaticalGender = GrammaticalGender(rawValue: morphology.grammaticalGender.rawValue)
        made.partOfSpeech = PartOfSpeech(rawValue: morphology.partOfSpeech.rawValue)
        made.number = GrammaticalNumber(rawValue: morphology.number.rawValue)
        made.grammaticalCase = GrammaticalCase(rawValue: morphology.grammaticalCase.rawValue)
        made.determination = Determination(rawValue: morphology.determination.rawValue)
        made.grammaticalPerson = GrammaticalPerson(rawValue: morphology.grammaticalPerson.rawValue)
        made.pronounType = PronounType(rawValue: morphology.pronounType.rawValue)
        made.definiteness = Definiteness(rawValue: morphology.definiteness.rawValue)
        if let pronoun = morphology.customPronoun(forLanguage: "en") {
            made.customPronouns["en"] = CustomPronoun._unconditionallyBridgeFromObjectiveC(pronoun)._pronoun
        }
        return made
    }
}
