// Changing words to follow a number: "1 apple", "2 apples".
//
// Used by: localized text with `^[...](inflect: true)` and `AttributedString.inflected`.
// Uses: the attributes `inflect`, `agreementArgument` and `localizedNumericArgument`.
// Main parts, in order: AttributedString.inflected, following the numbers in a text, English plurals, and the lists of
//   words that don't follow the rules.

extension AttributedString {
    /// The text with every marked piece changed to its grammar, and the marks taken away.
    public func inflected() -> AttributedString { inflected(arguments: []) }

    /// The same, for a region and for people. Their words stay as written: they only change by number.
    public func inflected(
        locale: Locale = .current, userTermOfAddress: TermOfAddress? = .currentUser,
        inflectionConcepts: [InflectionConcept] = []
    ) -> AttributedString {
        inflected(arguments: [])
    }

    /// `arguments` are the numbers of the localized text's arguments, for pieces that follow one of them.
    func inflected(arguments: [Double?]) -> AttributedString {
        var made = self
        let pieces = runs[\.inflect, \.agreementArgument].map { ($0.0, $0.1, $0.2) }
        for (rule, argument, range) in pieces.reversed() where rule != nil || argument != nil {
            let piece = AttributedString(self[range])
            var changed: AttributedString?
            switch rule {
            case .explicit(let morphology)?:
                changed = morphology.number.flatMap { piece.following(isOne: $0 == .singular) }
            case .automatic?:
                changed = piece.lastNumber.flatMap { piece.following(isOne: abs($0) == 1) }
            case nil:
                let place = (argument ?? 0) - 1
                if arguments.indices.contains(place), let number = arguments[place] {
                    changed = piece.following(isOne: abs(number) == 1)
                }
            }
            if changed == nil, let other = piece.runs.first?.inflectionAlternative { changed = other }
            if let changed { made.replaceSubrange(range, with: changed) }
        }
        made.inflect = nil
        made.agreementArgument = nil
        made.agreementConcept = nil
        made.referentConcept = nil
        made.inflectionAlternative = nil
        return made
    }

    /// The last number that was put into the text.
    private var lastNumber: Double? {
        runs.reversed().lazy.compactMap { $0.localizedNumericArgument?.number }.first
    }

    /// The text with its noun for one thing or for several; nothing when it already fits.
    private func following(isOne: Bool) -> AttributedString? {
        let text = String(characters)
        let language = runs.first?.languageIdentifier ?? "en"
        let change = switch Locale(identifier: language).languageCode {
        case "en": EnglishPlural.change(in: text, toOne: isOne)
        case "de" where !isOne: GermanPlural.change(in: text)
        default: nil as (Range<String.Index>, String)?
        }
        guard let (word, plural) = change else { return nil }
        let start = text.distance(from: text.startIndex, to: word.lowerBound)
        let count = text.distance(from: word.lowerBound, to: word.upperBound)
        let first = characters.index(startIndex, offsetBy: start), last = characters.index(first, offsetBy: count)
        // The whole piece now depends on the number, so it carries the number's attributes.
        let attributes = runs.first { $0.localizedNumericArgument != nil }?.attributes ?? AttributeContainer()
        var made = self
        made.replaceSubrange(
            first..<last,
            with: AttributedString(plural, attributes: self[first..<last].runs.first?.attributes ?? .init())
        )
        made.mergeAttributes(attributes)
        return made
    }
}

extension
    AttributeScopes.FoundationAttributes.LocalizedStringArgumentAttributes.LocalizedNumericArgumentAttribute.Value
{
    var number: Double {
        switch self {
        case .uint(let value): Double(value)
        case .int(let value): Double(value)
        case .double(let value): value
        case .decimal(let value): NSDecimalNumber(decimal: value).doubleValue
        }
    }
}

/// The plural of English words.
enum EnglishPlural {
    /// The word in `text` that follows the number, and its other form; nothing when no word changes.
    static func change(in text: String, toOne: Bool) -> (Range<String.Index>, String)? {
        var words: [Range<String.Index>] = []
        var start: String.Index?
        for place in text.indices {
            if text[place].isLetter || (start != nil && (text[place] == "-" || text[place] == "'")) {
                start = start ?? place
            } else if let begun = start {
                words.append(begun..<place)
                start = nil
            }
        }
        if let begun = start { words.append(begun..<text.endIndex) }
        // Only what comes after the last "and" follows the last number, and "item in cart" is about the item.
        if let joined = words.lastIndex(where: { ["and", "or"].contains(text[$0]) }) { words.removeSubrange(...joined) }
        if let preposition = words.firstIndex(where: { prepositions.contains(String(text[$0])) }), preposition > 0 {
            words.removeSubrange(preposition...)
        }
        guard let last = words.last else { return nil }
        if words.count > 1 {
            let lower = text[last].lowercased()
            if lower.hasSuffix("ed") || lower.hasSuffix("ing") || followers.contains(lower) { return nil }
            if words.dropLast().contains(where: { ![nil, "these", "those"].contains(verbs[text[$0].lowercased()]) }) {
                return nil
            }
        }
        let word = String(text[last])
        // A word for several stays by itself next to "1", and changes only together with a verb.
        if toOne, !words.contains(
            where: { verbs[text[$0].lowercased()] != nil || verbs.values.contains(text[$0].lowercased()) }
        ) {
            return nil
        }
        guard let other = toOne ? singular(of: word) : plural(of: word), other != word else { return nil }
        return (last, other)
    }

    /// The word for one thing, if `word` is for several.
    static func singular(of word: String) -> String? {
        let lower = word.lowercased()
        guard word.dropFirst() == lower.dropFirst(), !unchanged.contains(lower), verbs[lower] == nil else { return nil }
        if let known = irregular.first(where: { $0.value == lower })?.key { return known.matchingCase(of: word) }
        guard lower.count > 3, lower.hasSuffix("s") else { return nil }
        if ["ss", "us", "is"].contains(
            where: { lower.hasSuffix($0) }
        ) || lower == "lens" || lower == "atlas" || lower == "canvas" {
            return nil
        }
        let plain = String(word.dropLast()), withoutEnding = String(
            word.dropLast(2)
        ), withY = String(word.dropLast(3)) + "y"
        var guesses = [plain, withoutEnding, withY]
        if lower.hasSuffix("ies"), !endingInIe.contains(plain.lowercased()) { guesses = [withY, plain] }
        if ["xes", "ches", "shes", "sses", "zes"].contains(where: { lower.hasSuffix($0) }) {
            guesses = [withoutEnding, plain]
        }
        return guesses.first { plural(of: $0) == word }
    }

    static func plural(of word: String) -> String? {
        let lower = word.lowercased()
        // Names of things in capitals, such as "XP" and "iPhone", stay.
        guard word.dropFirst() == lower.dropFirst() else { return nil }
        if unchanged.contains(lower) || irregularPlurals.contains(lower) { return nil }
        if let known = verbs[lower] ?? irregular[lower] { return known.matchingCase(of: word) }
        if let dash = word.firstIndex(of: "-"), dash > word.startIndex {
            return plural(of: String(word[..<dash])).map { $0 + word[dash...] }
        }
        let vowels: Set<Character> = ["a", "e", "i", "o", "u"]
        let ending = Array(lower.suffix(3))
        guard let last = ending.last else { return nil }
        let before = ending.dropLast().last
        if last == "s" {
            if lower.hasSuffix("sis") { return word.dropLast(2) + "es" }
            let takesEnding = lower.hasSuffix("ss") || lower.hasSuffix("us") || lower.hasSuffix("lens")
                || lower == "gas"
            return takesEnding ? word + "es" : nil
        }
        if last == "x" || last == "z" || lower.hasSuffix("ch") || lower.hasSuffix("sh") {
            let doubles = last == "z" && before.map { vowels.contains($0) } == true && lower.count <= 4
            return word + (doubles ? "zes" : "es")
        }
        if last == "y", let before, !vowels.contains(before) { return word.dropLast() + "ies" }
        if last == "y", lower.hasSuffix("quy") { return word.dropLast() + "ies" }
        if lower.hasSuffix("man"), !["human", "german", "roman", "shaman", "talisman", "ottoman"].contains(lower) {
            return word.dropLast(2) + "en"
        }
        return word + "s"
    }

    private static let prepositions: Set<String> = [
        "in", "of", "on", "at", "for", "from", "with", "to", "per", "by", "until", "near"
    ]
    /// Words that may come after the noun without being one.
    private static let followers: Set<String> = [
        "ago", "ready", "left", "available", "new", "old", "active", "online", "offline", "more", "less", "away",
        "long", "free",
        "full", "empty", "open", "due", "late", "early", "high", "tall", "wide", "deep", "total", "complete",
        "incomplete",
    ]
    private static let verbs = ["is": "are", "was": "were", "has": "have", "this": "these", "that": "those",
    "isn't": "aren't",
        "wasn't": "weren't", "hasn't": "haven't", "does": "do", "doesn't": "don't"]
    private static let unchanged: Set<String> = [
        "sheep", "fish", "deer", "series", "species", "salmon", "trout", "aircraft", "spacecraft", "hovercraft",
        "offspring", "moose",
        "scissors", "news", "swine", "bison", "shrimp", "squid", "ox", "a", "an", "the", "headquarters", "pants",
        "trousers", "glasses",
        "gallows", "barracks", "means", "crossroads",
    ]
    private static let irregular = [
        "child": "children", "person": "people", "man": "men", "woman": "women", "foot": "feet", "tooth": "teeth",
        "goose": "geese",
        "mouse": "mice", "louse": "lice", "die": "dice", "datum": "data", "criterion": "criteria",
        "phenomenon": "phenomena",
        "bacterium": "bacteria", "stimulus": "stimuli", "alumnus": "alumni", "nucleus": "nuclei", "knife": "knives",
        "wife": "wives",
        "life": "lives", "midwife": "midwives", "leaf": "leaves", "loaf": "loaves", "half": "halves", "calf": "calves",
        "wolf": "wolves",
        "werewolf": "werewolves", "shelf": "shelves", "bookshelf": "bookshelves", "self": "selves", "elf": "elves",
        "dwarf": "dwarves",
        "thief": "thieves", "sheaf": "sheaves", "scarf": "scarves", "hoof": "hooves", "wharf": "wharves",
        "hero": "heroes",
        "superhero": "superheroes", "potato": "potatoes", "tomato": "tomatoes", "veto": "vetoes",
        "torpedo": "torpedoes",
        "mosquito": "mosquitoes", "volcano": "volcanoes", "tornado": "tornadoes", "mango": "mangoes",
        "cargo": "cargoes",
        "buffalo": "buffaloes", "domino": "dominoes", "embargo": "embargoes", "grandchild": "grandchildren",
        "salesperson": "salespeople", "businessperson": "businesspeople", "eyetooth": "eyeteeth", "dormouse": "dormice",
    ]
    private static let endingInIe: Set<String> = [
        "cookie", "movie", "zombie", "pie", "tie", "brownie", "genie", "rookie", "smoothie", "selfie", "calorie",
        "hoodie", "goalie",
        "birdie", "newbie", "prairie", "pixie", "magpie", "lie", "veggie", "hippie", "doggie", "foodie", "sweetie",
        "eerie", "walkie",
    ]
    private static let irregularPlurals = Set(irregular.values)
}

extension String {
    fileprivate func matchingCase(of word: String) -> String {
        word.first?.isUppercase == true ? prefix(1).uppercased() + dropFirst() : self
    }
}

/// Changes marked words for `-[NSAttributedString attributedStringByInflectingString]`; the caller owns what comes
/// back.
@_cdecl("gamebridge_inflected")
public func gamebridgeInflected(_ text: NSAttributedString) -> Unmanaged<NSAttributedString> {
    Unmanaged.passRetained(NSAttributedString(AttributedString(text).inflected()))
}
