// The plural of German nouns: "1 Apfel", "2 Äpfel".
//
// Used by: `AttributedString.inflected`. Uses: nothing.
// Main parts, in order: finding the noun, the plural by the noun's ending, and the list of nouns whose ending doesn't
// tell.

enum GermanPlural {
    /// The last noun after the number, and its plural; nothing when no word changes.
    static func change(in text: String) -> (Range<String.Index>, String)? {
        var end = text.endIndex
        while end > text.startIndex {
            while end > text.startIndex, !text[text.index(before: end)].isLetter { end = text.index(before: end) }
            var start = end
            while start > text.startIndex, text[text.index(before: start)].isLetter {
                start = text.index(before: start)
            }
            guard start < end else { return nil }
            if text[start].isUppercase {
                let word = String(text[start..<end])
                return plural(of: word).flatMap { $0 == word ? nil : (start..<end, $0) }
            }
            end = start
        }
        return nil
    }

    static func plural(of word: String) -> String? {
        let lower = word.lowercased()
        // A compound follows its last part: "Goldmünze" like "Münze". The longest known part wins.
        for start in lower.indices {
            guard let known = nouns[String(lower[start...])] else { continue }
            let before = word[
                ..<word.index(word.startIndex, offsetBy: lower.distance(from: lower.startIndex, to: start))
            ]
            return before.isEmpty ? known.prefix(1).uppercased() + known.dropFirst() : before + known
        }
        for (ending, change) in endings where lower.hasSuffix(ending) && lower.count > ending.count + 1 {
            return word + change
        }
        return nil
    }

    /// Endings that always take the same plural.
    private static let endings = [
        ("innen", ""), ("in", "nen"), ("ung", "en"), ("heit", "en"), ("keit", "en"), ("schaft", "en"), ("ion", "en"),
        ("tät", "en"),
        ("ik", "en"), ("ur", "en"), ("enz", "en"), ("anz", "en"), ("ei", "en"), ("ling", "e"), ("ment", "e"),
        ("chen", ""), ("lein", ""),
        ("e", "n"), ("a", "s"), ("o", "s"), ("y", "s"), ("eur", "e"), ("ist", "en"), ("ant", "en"), ("ent", "en"),
    ]

    private static let nouns: [String: String] = {
        var made: [String: String] = [:]
        for pair in list.split(whereSeparator: \.isWhitespace) {
            let parts = pair.split(separator: "/")
            made[String(parts[0])] = String(parts[parts.count - 1])
        }
        return made
    }()

    /// Each noun with its plural; a noun alone stays as it is.
    private static let list = """
        apfel/äpfel haus/häuser kind/kinder mann/männer wort/wörter buch/bücher bild/bilder spiel/spiele tag/tage
        jahr/jahre
        monat/monate stunde/stunden minute/minuten sekunde/sekunden woche/wochen frau/frauen punkt/punkte stern/sterne
        herz/herzen
        leben spieler gegner feind/feinde freund/freunde schwert/schwerter schild/schilde bogen/bögen pfeil/pfeile
        helm/helme
        ring/ringe trank/tränke schatz/schätze schlüssel turm/türme burg/burgen stadt/städte dorf/dörfer land/länder
        berg/berge wald/wälder baum/bäume blatt/blätter stein/steine fluss/flüsse see/seen meer/meere insel/inseln
        weg/wege
        zug/züge platz/plätze raum/räume tür/türen fenster boden/böden wand/wände dach/dächer stuhl/stühle tisch/tische
        bett/betten
        tier/tiere hund/hunde katze/katzen vogel/vögel fisch/fische pferd/pferde kuh/kühe schwein/schweine schaf/schafe
        wolf/wölfe
        bär/bären maus/mäuse drache/drachen held/helden könig/könige ritter zauberer magier krieger soldat/soldaten
        geist/geister
        monster dämon/dämonen gott/götter mensch/menschen person/personen auto/autos wagen rad/räder schiff/schiffe
        boot/boote
        flugzeug/flugzeuge kampf/kämpfe krieg/kriege sieg/siege niederlage/niederlagen angriff/angriffe schlag/schläge
        schuss/schüsse
        treffer sprung/sprünge schritt/schritte lauf/läufe versuch/versuche erfolg/erfolge fehler preis/preise
        gewinn/gewinne
        geschenk/geschenke paket/pakete kiste/kisten truhe/truhen beutel sack/säcke korb/körbe topf/töpfe glas/gläser
        flasche/flaschen
        karte/karten deck/decks würfel zahl/zahlen nummer/nummern name/namen brief/briefe nachricht/nachrichten
        satz/sätze
        frage/fragen antwort/antworten aufgabe/aufgaben auftrag/aufträge ziel/ziele level stufe/stufen rang/ränge
        gruppe/gruppen
        team/teams gast/gäste vater/väter mutter/mütter bruder/brüder schwester/schwestern sohn/söhne tochter/töchter
        kopf/köpfe hand/hände arm/arme bein/beine fuß/füße auge/augen ohr/ohren nase/nasen mund/münder zahn/zähne
        haar/haare
        ei/eier brot/brote kuchen käse wurst/würste nuss/nüsse birne/birnen kirsche/kirschen blume/blumen rose/rosen
        gras/gräser
        feld/felder garten/gärten park/parks straße/straßen brücke/brücken hafen/häfen markt/märkte laden/läden
        werk/werke
        gerät/geräte handy/handys computer datei/dateien ordner seite/seiten zeile/zeilen spalte/spalten liste/listen
        film/filme lied/lieder song/songs album/alben video/videos foto/fotos kommentar/kommentare
        teil/teile stück/stücke stoff/stoffe metall/metalle edelstein/edelsteine diamant/diamanten rubin/rubine
        kristall/kristalle
        münze/münzen taler gold silber holz/hölzer eisen erz/erze kohle/kohlen feuer blitz/blitze wasser/wasser
        meter kilometer zentimeter liter gramm kilogramm euro/euro dollar/dollar cent/cent prozent/prozente grad/grad
        rahmen kreis/kreise block/blöcke knopf/knöpfe hebel schalter messer gabel/gabeln löffel hammer/hämmer axt/äxte
        nagel/nägel
        gang/gänge kanal/kanäle plan/pläne test/tests punktestand/punktestände bestwert/bestwerte rekord/rekorde
        artikel termin/termine ereignis/ereignisse ergebnis/ergebnisse zeugnis/zeugnisse geheimnis/geheimnisse
        sommer winter abend/abende nacht/nächte morgen mittag/mittage fall/fälle grund/gründe ort/orte
        kunde/kunden arzt/ärzte lehrer schüler student/studenten arbeiter fahrer besucher teilnehmer nutzer benutzer
        """
}
