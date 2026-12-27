// Measured amounts as text: the format style, its attributed form and the ways units are chosen.
//
// Used by: `Measurement.formatted()`, `Duration.UnitsFormatStyle`, programs and the toolkit's `Text`.
// Uses: ICUMeasurementNumberFormatter, ByteCountFormatStyle, the units' own symbols.
// Main parts, in order: MeasurementFormatUnitUsage, Measurement.FormatStyle, its byte count style,
// the attributed styles, `formatted`, and the names of the units.

/// What an amount is for, which decides the unit it is shown in.
public struct MeasurementFormatUnitUsage<UnitType> : Codable, Hashable, Sendable where UnitType : Dimension {
    var usage: ICUMeasurementNumberFormatter.Usage

    init(_ usage: ICUMeasurementNumberFormatter.Usage) { self.usage = usage }

    /// The usual unit of the region.
    public static var general: Self { Self(.general) }

    /// The unit the amount came with.
    public static var asProvided: Self { Self(.asProvided) }
}

extension MeasurementFormatUnitUsage where UnitType == UnitTemperature {
    public static var weather: Self { Self(.weather) }
    public static var person: Self { Self(.person) }
}

extension MeasurementFormatUnitUsage where UnitType == UnitLength {
    public static var person: Self { Self(.person) }
    public static var road: Self { Self(.road) }
    public static var personHeight: Self { Self(.personHeight) }
    public static var visibility: Self { Self(.visibility) }
    public static var focalLength: Self { Self(.focalLength) }
    public static var rainfall: Self { Self(.rainfall) }
    public static var snowfall: Self { Self(.snowfall) }
}

extension MeasurementFormatUnitUsage where UnitType == UnitEnergy {
    public static var food: Self { Self(.food) }
    public static var workout: Self { Self(.food) }
}

extension MeasurementFormatUnitUsage where UnitType == UnitMass {
    public static var personWeight: Self { Self(.person) }
}

extension MeasurementFormatUnitUsage where UnitType == UnitSpeed {
    public static var wind: Self { Self(.wind) }
}

extension MeasurementFormatUnitUsage where UnitType == UnitPressure {
    public static var barometric: Self { Self(.barometric) }
}

extension MeasurementFormatUnitUsage where UnitType == UnitVolume {
    public static var liquid: Self { Self(.fluid) }
}

extension ICUMeasurementNumberFormatter.Usage : Codable {}

extension Measurement where UnitType : Dimension {
    /// Turns an amount into text, in the unit and with the words of a region.
    public struct FormatStyle : Foundation.FormatStyle, Sendable {
        /// How long the name of the unit is.
        public struct UnitWidth : Codable, Hashable, Sendable {
            enum Option : Int, Codable, Hashable {
                case wide
                case abbreviated
                case narrow
            }

            var option: Option

            public static var wide: Self { .init(option: .wide) }
            public static var abbreviated: Self { .init(option: .abbreviated) }
            public static var narrow: Self { .init(option: .narrow) }

            var skeleton: String { icuWidth.rawValue }

            var icuWidth: ICUMeasurementNumberFormatter.UnitWidth {
                switch option {
                case .wide: .wide
                case .abbreviated: .abbreviated
                case .narrow: .narrow
                }
            }
        }

        public var width: UnitWidth
        public var locale: Locale
        public var numberFormatStyle: FloatingPointFormatStyle<Double>?
        public var usage: MeasurementFormatUnitUsage<UnitType>?
        var _hidesScaleName = false

        /// The same style, with the parts of the text marked.
        public var attributed: AttributedStyle { AttributedStyle(innerStyle: self) }

        public init(
            width: UnitWidth, locale: Locale = .autoupdatingCurrent,
            usage: MeasurementFormatUnitUsage<UnitType> = .general,
            numberFormatStyle: FloatingPointFormatStyle<Double>? = nil
        ) {
            self.width = width
            self.locale = locale
            self.usage = usage
            self.numberFormatStyle = numberFormatStyle
        }

        public func locale(_ locale: Locale) -> Self {
            var style = self
            style.locale = locale
            return style
        }

        public func format(_ measurement: Measurement<UnitType>) -> String {
            if let (formatter, value) = formatter(for: measurement), let text = formatter.format(value) {
                return text
            }
            return "\(plainNumber(measurement.value)) \(measurement.unit.symbol)"
        }

        func attributedFormat(_ measurement: Measurement<UnitType>) -> AttributedString {
            if let (formatter, value) = formatter(for: measurement) {
                return formatter.attributedFormat(.floatingPoint(value))
            }
            return AttributedString("\(plainNumber(measurement.value)) \(measurement.unit.symbol)")
        }

        private func plainNumber(_ value: Double) -> String {
            (numberFormatStyle ?? .number).locale(locale).format(value)
        }

        /// The writer for a unit, and the amount in the unit it wants. Nothing for a unit without a public name.
        private func formatter(for measurement: Measurement<UnitType>) -> (ICUMeasurementNumberFormatter, Double)? {
            var unit: Dimension = measurement.unit
            var value = measurement.value
            var asked: ICUMeasurementNumberFormatter.Usage?
            if let usage, usage.usage != .asProvided {
                if unit is UnitTemperature {
                    let shown: UnitTemperature = locale._usesFahrenheit ? .fahrenheit : .celsius
                    value = shown.converter.value(fromBaseUnitValue: unit.converter.baseUnitValue(fromValue: value))
                    unit = shown
                } else if unit._icuUnitName == nil || unit.isEqual(bloodSugar) {
                    // A unit without a public name is counted in the main unit of its kind.
                    value = unit.converter.baseUnitValue(fromValue: value)
                    unit = type(of: unit).baseUnit()
                    if unit is UnitInformationStorage {
                        unit = UnitInformationStorage.bytes
                        value = unit.converter.value(fromBaseUnitValue: value)
                    }
                }
                if kindsWithUsualUnits.contains(where: { unit.isKind(of: $0) }) { asked = usage.usage }
            }
            guard let name = unit._icuUnitName ?? (asked == nil ? nil : baseUnitNames[unit.symbol]) else { return nil }
            let hidden = _hidesScaleName && unit is UnitTemperature
            let digits = numberFormatStyle ?? (
                hidden && usage?.usage != .asProvided ? .number.precision(.fractionLength(0)) : nil
            )
            // Grams in a liter are as many as kilograms in a cubic meter, which is the name the public list knows.
            let written = hidden ? "measure-unit/temperature-generic" : name.contains(
                "-per-cubic-"
            ) ? "unit/\(name)" : "measure-unit/\(name)"
            let skeleton = ICUMeasurementNumberFormatter.skeleton(
                written, width: width.icuWidth, usage: asked, numberFormatStyle: digits)
            return ICUMeasurementNumberFormatter.create(for: skeleton, locale: locale).map { ($0, value) }
        }
    }

    /// Turns an amount into text with its number and unit marked.
    @dynamicMemberLookup
    public struct AttributedStyle : Foundation.FormatStyle, Sendable {
        var innerStyle: Measurement<UnitType>.FormatStyle

        public func format(_ measurement: Measurement<UnitType>) -> AttributedString {
            innerStyle.attributedFormat(measurement)
        }

        public func locale(_ locale: Locale) -> Self {
            Self(innerStyle: innerStyle.locale(locale))
        }

        public subscript<T>(dynamicMember key: KeyPath<Measurement<UnitType>.FormatStyle, T>) -> T {
            innerStyle[keyPath: key]
        }

        public subscript<T>(dynamicMember key: WritableKeyPath<Measurement<UnitType>.FormatStyle, T>) -> T {
            get { innerStyle[keyPath: key] }
            set { innerStyle[keyPath: key] = newValue }
        }
    }

    public func formatted<S>(_ style: S) -> S.FormatOutput where S : Foundation.FormatStyle,
    S.FormatInput == Measurement<UnitType> {
        style.format(self)
    }

    public func formatted() -> String {
        formatted(.measurement(width: .abbreviated))
    }
}

extension Measurement.FormatStyle where UnitType == UnitTemperature {
    /// Whether only the degree sign is shown.
    public var hidesScaleName: Bool {
        get { _hidesScaleName }
        set { _hidesScaleName = newValue }
    }

    public init(
        width: UnitWidth = .abbreviated, locale: Locale = .autoupdatingCurrent,
        usage: MeasurementFormatUnitUsage<UnitType> = .general,
        hidesScaleName: Bool = false, numberFormatStyle: FloatingPointFormatStyle<Double>? = nil
    ) {
        self.init(width: width, locale: locale, usage: usage, numberFormatStyle: numberFormatStyle)
        self._hidesScaleName = hidesScaleName
    }
}

extension Measurement.FormatStyle where UnitType == UnitInformationStorage {
    /// Turns an amount of storage into the text file sizes are shown with.
    public struct ByteCount : Foundation.FormatStyle, Sendable {
        public typealias Style = ByteCountFormatStyle.Style
        public typealias Units = ByteCountFormatStyle.Units

        public var style: Style
        public var allowedUnits: Units
        public var spellsOutZero: Bool
        public var includesActualByteCount: Bool
        public var locale: Locale

        public var attributed: Measurement<UnitInformationStorage>.AttributedStyle.ByteCount {
            .init(
                style: style, allowedUnits: allowedUnits, spellsOutZero: spellsOutZero,
                includesActualByteCount: includesActualByteCount,
                locale: locale)
        }

        public init(
            style: Style, allowedUnits: Units, spellsOutZero: Bool, includesActualByteCount: Bool, locale: Locale
        ) {
            self.style = style
            self.allowedUnits = allowedUnits
            self.spellsOutZero = spellsOutZero
            self.includesActualByteCount = includesActualByteCount
            self.locale = locale
        }

        public func format(_ value: Measurement<UnitInformationStorage>) -> String {
            String(attributed.format(value).characters)
        }

        public func locale(_ locale: Locale) -> Self {
            var style = self
            style.locale = locale
            return style
        }
    }
}

extension Measurement.AttributedStyle where UnitType == UnitInformationStorage {
    /// Turns an amount of storage into marked text.
    public struct ByteCount : Foundation.FormatStyle, Sendable {
        public typealias Style = ByteCountFormatStyle.Style
        public typealias Units = ByteCountFormatStyle.Units

        var inner: ByteCountFormatStyle.Attributed

        public var style: Style {
            get { inner.style }
            set { inner.style = newValue }
        }
        public var allowedUnits: Units {
            get { inner.allowedUnits }
            set { inner.allowedUnits = newValue }
        }
        public var spellsOutZero: Bool {
            get { inner.spellsOutZero }
            set { inner.spellsOutZero = newValue }
        }
        public var includesActualByteCount: Bool {
            get { inner.includesActualByteCount }
            set { inner.includesActualByteCount = newValue }
        }
        public var locale: Locale {
            get { inner.locale }
            set { inner.locale = newValue }
        }

        public init(
            style: Style, allowedUnits: Units, spellsOutZero: Bool, includesActualByteCount: Bool, locale: Locale
        ) {
            inner = .init(
                style: style, allowedUnits: allowedUnits, spellsOutZero: spellsOutZero,
                includesActualByteCount: includesActualByteCount,
                locale: locale)
        }

        public func format(_ value: Measurement<UnitInformationStorage>) -> AttributedString {
            let bytes = value.converted(to: .bytes).value
            return inner._format(.floatingPoint(bytes), doubleValue: bytes)
        }

        public func locale(_ locale: Locale) -> Self {
            var style = self
            style.locale = locale
            return style
        }
    }
}

extension FormatStyle {
    public static func measurement<UnitType>(
        width: Measurement<UnitType>.FormatStyle.UnitWidth, usage: MeasurementFormatUnitUsage<UnitType> = .general,
        numberFormatStyle: FloatingPointFormatStyle<Double>? = nil
    ) -> Self where Self == Measurement<UnitType>.FormatStyle, UnitType : Dimension {
        Self(width: width, usage: usage, numberFormatStyle: numberFormatStyle)
    }

    public static func measurement(
        width: Measurement<UnitTemperature>.FormatStyle.UnitWidth = .abbreviated,
        usage: MeasurementFormatUnitUsage<UnitTemperature> = .general,
        hidesScaleName: Bool = false, numberFormatStyle: FloatingPointFormatStyle<Double>? = nil
    ) -> Self where Self == Measurement<UnitTemperature>.FormatStyle {
        Self(width: width, usage: usage, hidesScaleName: hidesScaleName, numberFormatStyle: numberFormatStyle)
    }
}

extension FormatStyle where Self == Measurement<UnitInformationStorage>.FormatStyle.ByteCount {
    public static func byteCount(
        style: Self.Style, allowedUnits: Self.Units = .all, spellsOutZero: Bool = true,
        includesActualByteCount: Bool = false
    ) -> Self {
        Self(
            style: style, allowedUnits: allowedUnits, spellsOutZero: spellsOutZero,
            includesActualByteCount: includesActualByteCount,
            locale: .autoupdatingCurrent)
    }
}

extension Locale {
    /// Whether the region tells the weather in Fahrenheit.
    fileprivate var _usesFahrenheit: Bool {
        if let unit = Components(identifier: identifier).temperatureName { return unit == "fahrenhe" }
        return [
            "US", "BS", "BZ", "KY", "PR", "PW", "GU", "VI", "AS", "MH", "FM", "MP", "UM", "LR"
        ].contains(region?.identifier ?? "")
    }
}

extension Locale.Components {
    /// The scale the name of a locale asks for with `mu`.
    fileprivate var temperatureName: String? { Locale.keywordValue(identifier: icuIdentifier, key: "mu") }
}

extension Unit {
    /// The unit's name in the public list of units (CLDR), found by its kind and symbol.
    fileprivate var _icuUnitName: String? {
        for (kind, names) in icuUnitNames where isKind(of: kind) { return names[symbol] }
        return nil
    }
}

/// The kinds of units that each region has usual ones for.
private let kindsWithUsualUnits: [AnyClass] = [
    UnitArea.self, UnitConcentrationMass.self, UnitEnergy.self, UnitFuelEfficiency.self, UnitLength.self, UnitMass.self,
    UnitPower.self,
    UnitPressure.self, UnitSpeed.self, UnitVolume.self,
]

/// Its public name is only for blood sugar, so it is shown only when asked for by itself.
private let bloodSugar = UnitConcentrationMass.milligramsPerDeciliter

/// Main units whose own symbol is shown when they are asked for by themselves.
private let baseUnitNames = ["N/m²": "pressure-pascal", "g/L": "kilogram-per-cubic-meter"]

/// The names of the units in the public list of units (CLDR), by the symbols Foundation gives them.
private let icuUnitNames: [(AnyClass, [String: String])] = [
    (UnitAcceleration.self, ["m/s²": "acceleration-meter-per-square-second", "g": "acceleration-g-force"]),
    (UnitAngle.self, [
        "°": "angle-degree", "ʹ": "angle-arc-minute", "′": "angle-arc-minute", "ʺ": "angle-arc-second",
        "″": "angle-arc-second",
        "rad": "angle-radian", "rev": "angle-revolution",
    ]),
    (UnitArea.self, [
        "km²": "area-square-kilometer", "m²": "area-square-meter", "cm²": "area-square-centimeter",
        "in²": "area-square-inch",
        "ft²": "area-square-foot", "yd²": "area-square-yard", "mi²": "area-square-mile", "ac": "area-acre",
        "ha": "area-hectare",
    ]),
    (UnitConcentrationMass.self, ["mg/dL": "concentr-milligram-ofglucose-per-deciliter"]),
    (UnitDispersion.self, ["ppm": "concentr-permillion"]),
    (UnitDuration.self, [
        "hr": "duration-hour", "h": "duration-hour", "min": "duration-minute", "s": "duration-second",
        "sec": "duration-second",
        "ms": "duration-millisecond", "µs": "duration-microsecond", "μs": "duration-microsecond",
        "ns": "duration-nanosecond",
    ]),
    (UnitElectricCurrent.self, ["A": "electric-ampere", "mA": "electric-milliampere"]),
    (UnitElectricPotentialDifference.self, ["V": "electric-volt"]),
    (UnitElectricResistance.self, ["Ω": "electric-ohm"]),
    (UnitEnergy.self, [
        "kJ": "energy-kilojoule", "J": "energy-joule", "kCal": "energy-kilocalorie", "cal": "energy-calorie",
        "kWh": "energy-kilowatt-hour",
    ]),
    (
        UnitFrequency.self,
        [
            "GHz": "frequency-gigahertz",
            "MHz": "frequency-megahertz",
            "kHz": "frequency-kilohertz",
            "Hz": "frequency-hertz"
        ]
    ),
    (UnitFuelEfficiency.self, [
        "L/100km": "consumption-liter-per-100-kilometer",
    ]),
    (UnitIlluminance.self, ["lx": "light-lux"]),
    (UnitInformationStorage.self, [
        "bit": "digital-bit", "b": "digital-bit", "B": "digital-byte", "kb": "digital-kilobit",
        "kB": "digital-kilobyte",
        "Mb": "digital-megabit", "MB": "digital-megabyte", "Gb": "digital-gigabit", "GB": "digital-gigabyte",
        "Tb": "digital-terabit",
        "TB": "digital-terabyte", "PB": "digital-petabyte",
    ]),
    (UnitLength.self, [
        "km": "length-kilometer", "m": "length-meter", "dm": "length-decimeter", "cm": "length-centimeter",
        "mm": "length-millimeter",
        "µm": "length-micrometer", "μm": "length-micrometer", "nm": "length-nanometer", "pm": "length-picometer",
        "in": "length-inch",
        "ft": "length-foot", "yd": "length-yard", "mi": "length-mile", "smi": "length-mile-scandinavian",
        "ly": "length-light-year",
        "NM": "length-nautical-mile", "nmi": "length-nautical-mile", "ftm": "length-fathom", "fur": "length-furlong",
        "ua": "length-astronomical-unit", "au": "length-astronomical-unit", "pc": "length-parsec",
    ]),
    (UnitMass.self, [
        "kg": "mass-kilogram", "g": "mass-gram", "mg": "mass-milligram", "µg": "mass-microgram", "μg": "mass-microgram",
        "oz": "mass-ounce",
        "lb": "mass-pound", "st": "mass-stone", "t": "mass-metric-ton", "ton": "mass-ton", "ct": "mass-carat",
        "oz t": "mass-ounce-troy",
    ]),
    (
        UnitPower.self,
        [
            "GW": "power-gigawatt",
            "MW": "power-megawatt",
            "kW": "power-kilowatt",
            "W": "power-watt",
            "mW": "power-milliwatt",
            "hp": "power-horsepower"
        ]
    ),
    (UnitPressure.self, [
        "hPa": "pressure-hectopascal", "inHg": "pressure-inch-ofhg", "mbar": "pressure-millibar",
        "mmHg": "pressure-millimeter-ofhg",
        "psi": "pressure-pound-force-per-square-inch", "kPa": "pressure-kilopascal", "MPa": "pressure-megapascal",
        "bar": "pressure-bar",
        "Pa": "pressure-pascal",
    ]),
    (
        UnitSpeed.self,
        [
            "m/s": "speed-meter-per-second",
            "km/h": "speed-kilometer-per-hour",
            "mph": "speed-mile-per-hour",
            "kn": "speed-knot"
        ]
    ),
    (UnitTemperature.self, ["K": "temperature-kelvin", "°C": "temperature-celsius", "°F": "temperature-fahrenheit"]),
    (UnitVolume.self, [
        "ML": "volume-megaliter", "kL": "volume-cubic-meter", "L": "volume-liter", "dL": "volume-deciliter",
        "cL": "volume-centiliter",
        "mL": "volume-milliliter", "km³": "volume-cubic-kilometer", "m³": "volume-cubic-meter",
        "cm³": "volume-cubic-centimeter",
        "in³": "volume-cubic-inch", "ft³": "volume-cubic-foot", "yd³": "volume-cubic-yard", "mi³": "volume-cubic-mile",
        "af": "volume-acre-foot", "bsh": "volume-bushel", "tsp": "volume-teaspoon", "tbsp": "volume-tablespoon",
        "fl oz": "volume-fluid-ounce", "cup": "volume-cup", "pt": "volume-pint", "qt": "volume-quart",
        "gal": "volume-gallon",
        "metric cup": "volume-cup-metric",
    ]),
]
