// Lists the cases of the image enums and names them in debug output.
//
// Used by callers that walk or print pixel descriptions.
// Uses CoreGraphics' C enums.
//
// Main parts, in order: alpha, component, byte order, and pixel format.

@_exported import CoreGraphics

extension CGImageAlphaInfo: @retroactive CaseIterable {
    public static let allCases: [CGImageAlphaInfo] = [
        .none,
        .premultipliedLast,
        .premultipliedFirst,
        .last,
        .first,
        .noneSkipLast,
        .noneSkipFirst,
        .alphaOnly,
    ]
}

extension CGImageAlphaInfo: @retroactive CustomDebugStringConvertible {
    @_alwaysEmitIntoClient public var debugDescription: String {
        switch self {
        case .none: "none"
        case .premultipliedLast: "premultipliedLast"
        case .premultipliedFirst: "premultipliedFirst"
        case .last: "last"
        case .first: "first"
        case .noneSkipLast: "noneSkipLast"
        case .noneSkipFirst: "noneSkipFirst"
        case .alphaOnly: "alphaOnly"
        default: "init(rawValue: \(rawValue))"
        }
    }
}

extension CGImageComponentInfo: @retroactive CaseIterable {
    public static let allCases: [CGImageComponentInfo] = [.integer, .float]
}

extension CGImageComponentInfo: @retroactive CustomDebugStringConvertible {
    @_alwaysEmitIntoClient public var debugDescription: String {
        switch self {
        case .integer: "integer"
        case .float: "float"
        default: "init(rawValue: \(rawValue))"
        }
    }
}

extension CGImageByteOrderInfo: @retroactive CaseIterable {
    public static let allCases: [CGImageByteOrderInfo] = [
        .orderDefault,
        .order16Little,
        .order32Little,
        .order16Big,
        .order32Big,
    ]
}

extension CGImageByteOrderInfo: @retroactive CustomDebugStringConvertible {
    @_alwaysEmitIntoClient public var debugDescription: String {
        switch self {
        case .orderDefault: "orderDefault"
        case .order16Little: "order16Little"
        case .order32Little: "order32Little"
        case .order16Big: "order16Big"
        case .order32Big: "order32Big"
        default: "init(rawValue: \(rawValue))"
        }
    }
}

extension CGImagePixelFormatInfo: @retroactive CaseIterable {
    public static let allCases: [CGImagePixelFormatInfo] = [
        .packed,
        .RGB555,
        .RGB565,
        .RGB101010,
        .RGBCIF10,
    ]
}

extension CGImagePixelFormatInfo: @retroactive CustomDebugStringConvertible {
    @_alwaysEmitIntoClient public var debugDescription: String {
        switch self {
        case .packed: "packed"
        case .RGB555: "RGB555"
        case .RGB565: "RGB565"
        case .RGB101010: "RGB101010"
        case .RGBCIF10: "RGBCIF10"
        default: "init(rawValue: \(rawValue))"
        }
    }
}
