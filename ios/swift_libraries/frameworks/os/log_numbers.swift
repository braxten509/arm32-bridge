// Delays numeric log values until the logger reads them.
//
// Used by interpolated log messages.
// Uses the byte buffer and the format choices for numbers.
//
// Main parts, in order: integers, floating-point values, and named number formats.

extension OSLogInterpolation {
    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> Int, format: OSLogIntegerFormatting = .decimal,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendInteger(number, format: format, align: align, privacy: privacy)
    }

    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> Int8, format: OSLogIntegerFormatting = .decimal,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendInteger(number, format: format, align: align, privacy: privacy)
    }

    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> Int16, format: OSLogIntegerFormatting = .decimal,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendInteger(number, format: format, align: align, privacy: privacy)
    }

    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> Int32, format: OSLogIntegerFormatting = .decimal,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendInteger(number, format: format, align: align, privacy: privacy)
    }

    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> Int64, format: OSLogIntegerFormatting = .decimal,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendInteger(number, format: format, align: align, privacy: privacy)
    }

    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> UInt, format: OSLogIntegerFormatting = .decimal,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendInteger(number, format: format, align: align, privacy: privacy)
    }

    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> UInt8, format: OSLogIntegerFormatting = .decimal,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendInteger(number, format: format, align: align, privacy: privacy)
    }

    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> UInt16, format: OSLogIntegerFormatting = .decimal,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendInteger(number, format: format, align: align, privacy: privacy)
    }

    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> UInt32, format: OSLogIntegerFormatting = .decimal,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendInteger(number, format: format, align: align, privacy: privacy)
    }

    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> UInt64, format: OSLogIntegerFormatting = .decimal,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendInteger(number, format: format, align: align, privacy: privacy)
    }

    @_alwaysEmitIntoClient public mutating func appendInterpolation<Number: FixedWidthInteger>(
        _ number: @autoclosure @escaping () -> Number, format: OSLogIntegerFormatting = .decimal,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto, attributes: String
    ) {
        appendInteger(number, format: format, align: align, privacy: privacy, attributes: attributes)
    }

    @usableFromInline mutating func appendInteger<Number: FixedWidthInteger>(
        _ number: @escaping () -> Number, format: OSLogIntegerFormatting,
        align: OSLogStringAlignment, privacy: OSLogPrivacy, attributes: String = ""
    ) {
        guard argumentCount < maxOSLogArgumentCount else { return }
        guard let length = OSLogIntegerFormatting.formatSpecifierLengthModifier(Number.self) else { return }
        let conversion: String
        switch format.radix {
        case 8: conversion = "o"
        case 16: conversion = format.uppercase ? "X" : "x"
        default: conversion = Number.isSigned ? "d" : "u"
        }
        let prefix = (!Number.isSigned && format.explicitPositiveSign ? "+" : "") + format._prefix
        let sign = Number.isSigned && format.explicitPositiveSign ? "+" : ""
        let precision = format.minDigits == nil ? "" : ".*"
        formatString += prefix + "%" + logTags(privacy, attributes: attributes)
            + sign + align.modifier + precision + length + conversion
        appendMaskArgument(privacy)
        if let columns = align.minimumColumnWidth { appendAlignmentArgument(columns) }
        if let digits = format.minDigits { appendPrecisionArgument(digits) }
        addIntHeaders(privacy, MemoryLayout<Number>.size)
        arguments.append(number)
        argumentCount += 1
    }

    @usableFromInline mutating func appendAlignmentArgument(_ columns: @escaping () -> Int) {
        appendPrecisionAlignCount(columns, getArgumentHeader(privacy: .auto, type: .scalar))
    }

    @usableFromInline mutating func appendPrecisionArgument(_ count: @escaping () -> Int) {
        appendPrecisionAlignCount(count, getArgumentHeader(privacy: .auto, type: .count))
    }

    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> Float, format: OSLogFloatFormatting = .fixed,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendFloating({ Double(number()) }, format: format, align: align, privacy: privacy, attributes: "")
    }

    @_alwaysEmitIntoClient public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> Float, format: OSLogFloatFormatting = .fixed,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto, attributes: String
    ) {
        appendFloating({ Double(number()) }, format: format, align: align, privacy: privacy, attributes: attributes)
    }

    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> Double, format: OSLogFloatFormatting = .fixed,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendFloating(number, format: format, align: align, privacy: privacy, attributes: "")
    }

    @_alwaysEmitIntoClient public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> Double, format: OSLogFloatFormatting = .fixed,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto, attributes: String
    ) {
        appendFloating(number, format: format, align: align, privacy: privacy, attributes: attributes)
    }

    @usableFromInline mutating func appendFloating(
        _ number: @escaping () -> Double, format: OSLogFloatFormatting,
        align: OSLogStringAlignment, privacy: OSLogPrivacy, attributes: String
    ) {
        guard argumentCount < maxOSLogArgumentCount else { return }
        let sign = format.explicitPositiveSign ? "+" : ""
        let precision = format.precision == nil ? "" : ".*"
        formatString += "%" + logTags(privacy, attributes: attributes)
            + sign + align.modifier + precision + format.conversion
        appendMaskArgument(privacy)
        if let columns = align.minimumColumnWidth { appendAlignmentArgument(columns) }
        if let digits = format.precision { appendPrecisionArgument(digits) }
        addDoubleHeaders(privacy)
        arguments.append(number)
        argumentCount += 1
    }

    public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> Int32, format: OSLogInt32ExtendedFormat,
        privacy: OSLogPrivacy = .auto
    ) {
        appendInterpolation(number(), format: format, privacy: privacy, attributes: "")
    }

    @_alwaysEmitIntoClient public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> Int32, format: OSLogInt32ExtendedFormat,
        privacy: OSLogPrivacy = .auto, attributes: String
    ) {
        appendNamed(number, format: format, privacy: privacy, attributes: attributes)
    }

    @usableFromInline mutating func appendNamed(
        _ number: @escaping () -> Int32, format: OSLogInt32ExtendedFormat,
        privacy: OSLogPrivacy, attributes: String
    ) {
        let tags = attributes.isEmpty ? format.tag : format.tag + "," + attributes
        appendInteger(number, format: .decimal, align: .none, privacy: privacy, attributes: tags)
    }

    @_alwaysEmitIntoClient public mutating func appendInterpolation(
        _ number: @autoclosure @escaping () -> Int, format: OSLogIntExtendedFormat,
        privacy: OSLogPrivacy = .auto, attributes: String = ""
    ) {
        let tags = attributes.isEmpty ? format.tag : format.tag + "," + attributes
        appendInteger(number, format: .decimal, align: .none, privacy: privacy, attributes: tags)
    }

    public mutating func appendInterpolation(
        _ boolean: @autoclosure @escaping () -> Bool, format: OSLogBoolFormat = .truth,
        privacy: OSLogPrivacy = .auto
    ) {
        appendNamed({ boolean() ? 1 : 0 }, format: getInt32BoolFormat(format), privacy: privacy, attributes: "")
    }

    @usableFromInline func getInt32BoolFormat(_ format: OSLogBoolFormat) -> OSLogInt32ExtendedFormat {
        format == .answer ? .answer : .truth
    }
}

public enum OSLogBoolFormat: Hashable { case truth, answer }

public enum OSLogInt32ExtendedFormat: Hashable {
    case ipv4Address, secondsSince1970, darwinErrno, darwinMode, darwinSignal, machErrno
    case bitrate, bitrateIEC, byteCount, byteCountIEC, truth, answer

    var tag: String {
        switch self {
        case .ipv4Address: return "network:in_addr"
        case .secondsSince1970: return "time_t"
        case .darwinErrno: return "darwin.errno"
        case .darwinMode: return "darwin.mode"
        case .darwinSignal: return "darwin.signal"
        case .machErrno: return "mach.errno"
        case .bitrate: return "bitrate"
        case .bitrateIEC: return "iec-bitrate"
        case .byteCount: return "bytes"
        case .byteCountIEC: return "iec-bytes"
        case .truth: return "bool"
        case .answer: return "BOOL"
        }
    }
}

public enum OSLogIntExtendedFormat: Hashable {
    case bitrate, bitrateIEC, byteCount, byteCountIEC, secondsSince1970

    @usableFromInline var tag: String {
        switch self {
        case .bitrate: return "bitrate"
        case .bitrateIEC: return "iec-bitrate"
        case .byteCount: return "bytes"
        case .byteCountIEC: return "iec-bytes"
        case .secondsSince1970: return "time_t"
        }
    }
}
