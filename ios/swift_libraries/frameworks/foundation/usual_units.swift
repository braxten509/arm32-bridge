// The unit people in a region usually use for something: `UnitLength(forLocale: .current, usage: .personHeight)`.
//
// Used by: games and apps, through the classes for units.
// Uses: Locale's measurement system, and what Unicode's public list (CLDR) says about each region.
// Main parts, in order: the ways to make a unit, the general units, and the units for one use.

extension Dimension {
    /// The unit a region uses for this kind of amount.
    public convenience init(forLocale locale: Locale) {
        let unit = generalUnit(of: type(of: self), in: locale)
        self.init(symbol: unit.symbol, converter: unit.converter)
    }

    fileprivate convenience init(like unit: Dimension) {
        self.init(symbol: unit.symbol, converter: unit.converter)
    }
}

extension UnitTemperature {
    @_disfavoredOverload
    public convenience init(forLocale locale: Locale, usage: MeasurementFormatUnitUsage<UnitTemperature> = .general) {
        self.init(like: usualUnit(of: UnitTemperature.self, for: usage.usage, in: locale))
    }
}

extension UnitLength {
    @_disfavoredOverload
    public convenience init(forLocale locale: Locale, usage: MeasurementFormatUnitUsage<UnitLength> = .general) {
        self.init(like: usualUnit(of: UnitLength.self, for: usage.usage, in: locale))
    }
}

extension UnitEnergy {
    @_disfavoredOverload
    public convenience init(forLocale locale: Locale, usage: MeasurementFormatUnitUsage<UnitEnergy> = .general) {
        self.init(like: usualUnit(of: UnitEnergy.self, for: usage.usage, in: locale))
    }
}

extension UnitMass {
    @_disfavoredOverload
    public convenience init(forLocale locale: Locale, usage: MeasurementFormatUnitUsage<UnitMass> = .general) {
        self.init(like: usualUnit(of: UnitMass.self, for: usage.usage, in: locale))
    }
}

extension UnitPressure {
    @_disfavoredOverload
    public convenience init(forLocale locale: Locale, usage: MeasurementFormatUnitUsage<UnitPressure> = .general) {
        self.init(like: usualUnit(of: UnitPressure.self, for: usage.usage, in: locale))
    }
}

extension UnitSpeed {
    @_disfavoredOverload
    public convenience init(forLocale locale: Locale, usage: MeasurementFormatUnitUsage<UnitSpeed> = .general) {
        self.init(like: usualUnit(of: UnitSpeed.self, for: usage.usage, in: locale))
    }
}

extension UnitVolume {
    @_disfavoredOverload
    public convenience init(forLocale locale: Locale, usage: MeasurementFormatUnitUsage<UnitVolume> = .general) {
        self.init(like: usualUnit(of: UnitVolume.self, for: usage.usage, in: locale))
    }
}

private func generalUnit(of kind: Dimension.Type, in locale: Locale) -> Dimension {
    let system = locale.measurementSystem
    let isMetric = system == .metric
    return switch kind {
    case is UnitLength.Type: isMetric ? UnitLength.meters : UnitLength.feet
    case is UnitMass.Type: isMetric ? UnitMass.kilograms : UnitMass.pounds
    case is UnitVolume.Type: isMetric ? UnitVolume.liters : system == .uk
        ? UnitVolume.imperialGallons : UnitVolume.gallons
    case is UnitSpeed.Type: isMetric ? UnitSpeed.kilometersPerHour : UnitSpeed.milesPerHour
    case is UnitPressure.Type: isMetric ? UnitPressure.megapascals : UnitPressure.poundsForcePerSquareInch
    case is UnitArea.Type: isMetric ? UnitArea.squareMeters : UnitArea.squareFeet
    case is UnitEnergy.Type: system == .us ? UnitEnergy(
        symbol: "C", converter: UnitEnergy.kilocalories.converter
    ) : UnitEnergy.kilocalories
    case is UnitTemperature.Type: system == .us ? UnitTemperature.fahrenheit : UnitTemperature.celsius
    default: kind.baseUnit()
    }
}

private func usualUnit(
    of kind: Dimension.Type, for usage: ICUMeasurementNumberFormatter.Usage, in locale: Locale
) -> Dimension {
    let region = locale.region?.identifier ?? "US"
    let isMetric = locale.measurementSystem == .metric
    let special: Dimension? = switch usage {
    case .person where kind is UnitTemperature.Type, .weather:
        ["US", "BS", "BZ", "KY", "PR", "PW"].contains(region) ? UnitTemperature.fahrenheit : UnitTemperature.celsius
    case .person where kind is UnitMass.Type:
        region == "GB" ? UnitMass.stones : ["US", "HK"].contains(region) ? UnitMass.pounds : UnitMass.kilograms
    case .person: ["US", "GB", "CA", "IN"].contains(region) ? UnitLength.inches : UnitLength.centimeters
    case .personHeight: ["US", "GB", "CA", "IN"].contains(region) ? UnitLength.feet : UnitLength.centimeters
    case .road: region == "SE" ? UnitLength.scandinavianMiles : isMetric ? UnitLength.kilometers : UnitLength.miles
    case .rainfall: region == "US" ? UnitLength.inches : region == "BR"
        ? UnitLength.centimeters : UnitLength.millimeters
    case .snowfall: region == "US" ? UnitLength.inches : UnitLength.centimeters
    case .visibility: ["DE", "NL"].contains(region) ? UnitLength.meters : isMetric
        ? UnitLength.kilometers : UnitLength.miles
    case .focalLength: UnitLength.millimeters
    case .asProvided where kind is UnitLength.Type: isMetric ? UnitLength.kilometers : UnitLength.miles
    case .food: UnitEnergy.kilocalories
    case .barometric:
        switch region {
        case "US": UnitPressure.inchesOfMercury
        case "MX", "RU": UnitPressure.millimetersOfMercury
        case "BR", "EG", "GB", "IL", "TH": UnitPressure.millibars
        default: UnitPressure.hectopascals
        }
    case .wind:
        switch region {
        case "CN", "DK", "FI", "JP", "KR", "NO", "PL", "RU", "SE": UnitSpeed.metersPerSecond
        default: isMetric ? UnitSpeed.kilometersPerHour : UnitSpeed.milesPerHour
        }
    default: nil
    }
    return special ?? generalUnit(of: kind, in: locale)
}
