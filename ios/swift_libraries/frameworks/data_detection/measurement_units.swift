// The written unit names data detection knows, and finding measured amounts.
//
// Used by the matching entry point and by the coding of measurements.
// Uses Foundation's units.
//
// Main parts, in order: the table of spellings, the finder, and looking a unit up by symbol.

import Foundation

enum MeasurementUnits {
    private static var table: [(spellings: [String], units: [Dimension])] {
        [
            (["km", "kilometers", "kilometres", "kilometer"], [UnitLength.kilometers]),
            (["m", "meters", "metres", "meter", "metre"], [UnitLength.meters]),
            (["cm", "centimeters", "centimetres"], [UnitLength.centimeters]),
            (["mm", "millimeters", "millimetres"], [UnitLength.millimeters]),
            (["mi", "miles", "mile"], [UnitLength.miles]),
            (["ft", "feet", "foot"], [UnitLength.feet]),
            (["inches", "inch"], [UnitLength.inches]),
            (["yd", "yards", "yard"], [UnitLength.yards]),
            (["kg", "kilograms", "kilogram"], [UnitMass.kilograms]),
            (["g", "grams", "gram"], [UnitMass.grams]),
            (["mg", "milligrams"], [UnitMass.milligrams]),
            (["lb", "lbs", "pounds"], [UnitMass.pounds]),
            (["oz", "ounces", "ounce"], [UnitMass.ounces, UnitVolume.fluidOunces]),
            (["°C"], [UnitTemperature.celsius]),
            (["°F"], [UnitTemperature.fahrenheit]),
            (["L", "liters", "litres", "liter", "litre"], [UnitVolume.liters]),
            (["ml", "mL", "milliliters", "millilitres"], [UnitVolume.milliliters]),
            (["gal", "gallons", "gallon"], [UnitVolume.gallons]),
            (["cups", "cup"], [UnitVolume.cups]),
            (["tbsp", "tablespoons", "tablespoon"], [UnitVolume.tablespoons]),
            (["tsp", "teaspoons", "teaspoon"], [UnitVolume.teaspoons]),
            (["mph"], [UnitSpeed.milesPerHour]),
            (["km/h", "kph"], [UnitSpeed.kilometersPerHour]),
            (["m/s"], [UnitSpeed.metersPerSecond]),
            (["hours", "hour", "hr", "hrs"], [UnitDuration.hours]),
            (["min", "mins", "minutes", "minute"], [UnitDuration.minutes]),
            (["sec", "secs", "seconds", "second"], [UnitDuration.seconds]),
            (["KB"], [UnitInformationStorage.kilobytes]),
            (["MB"], [UnitInformationStorage.megabytes]),
            (["GB"], [UnitInformationStorage.gigabytes]),
            (["TB"], [UnitInformationStorage.terabytes]),
            (["Hz"], [UnitFrequency.hertz]),
            (["kHz"], [UnitFrequency.kilohertz]),
            (["MHz"], [UnitFrequency.megahertz]),
            (["GHz"], [UnitFrequency.gigahertz]),
            (["W", "watts"], [UnitPower.watts]),
            (["kW", "kilowatts"], [UnitPower.kilowatts]),
            (["kcal"], [UnitEnergy.kilocalories]),
        ]
    }

    static func find(in text: NSString) -> [FoundPiece] {
        let table = table
        // Longer spellings come first, so that "km" is not read as "k" or "m".
        let spellings = table.flatMap(\.spellings).sorted { $0.count > $1.count }
        let names = spellings.map { NSRegularExpression.escapedPattern(for: $0) }.joined(separator: "|")
        let pattern = "(?<![\\w.,])(-?(?:\\d{1,3}(?:,\\d{3})+|\\d+)(?:\\.\\d+)?)[ ]?(\(names))(?![\\w/])"
        return TextPatterns.search(pattern, in: text) { found in
            guard let digits = found[1], let value = Double(digits.replacingOccurrences(of: ",", with: "")),
                  let name = found[2], let entry = table.first(where: { $0.spellings.contains(name) })
            else { return nil }
            return .measurement(.init(value: value, possibleDimensions: entry.units))
        }
    }

    static func unit(withSymbol symbol: String) -> Dimension? {
        table.flatMap(\.units).first { $0.symbol == symbol }
    }
}
