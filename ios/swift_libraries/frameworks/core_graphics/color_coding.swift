// Saves colors and color spaces and reads them back.
//
// Used by games that store their colors with Codable.
// Uses the color space's name or profile data, and property lists.
//
// Main parts, in order: self replacement, color spaces, colors, and interpolation quality.

@_exported import CoreGraphics
import Foundation

// An extension of a protocol that is not for classes only may replace `self`, which lets the
// initializers below hand back an object that CoreGraphics made.
private protocol GraphicsReplacing {}

extension GraphicsReplacing {
    init(replacement: Self) { self = replacement }
}

extension CGColorSpace: GraphicsReplacing {}
extension CGColor: GraphicsReplacing {}

private func propertyList(of space: CGColorSpace) -> Any? {
    if let name = space.name { return name as String }
    return space.copyICCData() as Data?
}

private func colorSpace(from list: Any) -> CGColorSpace? {
    if let name = list as? String { return CGColorSpace(name: name as CFString) }
    if let profile = list as? Data { return CGColorSpace(iccData: profile as CFData) }
    return nil
}

private func propertyList(of color: CGColor) -> [String: Any]? {
    guard let space = color.colorSpace, let saved = propertyList(of: space),
        let components = color.components
    else { return nil }
    return ["space": saved, "components": components.map { Double($0) }]
}

private func color(from list: Any) -> CGColor? {
    guard let parts = list as? [String: Any], let saved = parts["space"], let space = colorSpace(from: saved),
        let numbers = parts["components"] as? [Double], numbers.count == space.numberOfComponents + 1
    else { return nil }
    let components = numbers.map { CGFloat($0) }
    return components.withUnsafeBufferPointer { CGColor(colorSpace: space, components: $0.baseAddress!) }
}

private func encodePropertyList(_ list: Any?, to encoder: any Encoder, value: Any) throws {
    guard let list else {
        let context = EncodingError.Context(
            codingPath: encoder.codingPath, debugDescription: "This value has no property list form.")
        throw EncodingError.invalidValue(value, context)
    }
    let data = try PropertyListSerialization.data(fromPropertyList: list, format: .binary, options: 0)
    var container = encoder.singleValueContainer()
    try container.encode(data)
}

private func decodePropertyList(from decoder: any Decoder) throws -> Any {
    let data = try decoder.singleValueContainer().decode(Data.self)
    return try PropertyListSerialization.propertyList(from: data, options: [], format: nil)
}

private func unreadable(_ decoder: any Decoder) -> DecodingError {
    DecodingError.dataCorrupted(
        DecodingError.Context(codingPath: decoder.codingPath, debugDescription: "Not a saved color value."))
}

@usableFromInline
internal func CGColorSpaceCreateWithPropertyList(plist: CFPropertyList?) -> Unmanaged<CGColorSpace>? {
    guard let plist, let space = colorSpace(from: plist) else { return nil }
    return Unmanaged.passRetained(space)
}

@usableFromInline
internal func CGColorSpaceCopyPropertyList(space: CGColorSpace?) -> Unmanaged<CFPropertyList>? {
    guard let space, let list = propertyList(of: space) else { return nil }
    return Unmanaged.passRetained(list as AnyObject)
}

@usableFromInline
internal func CGColorCreateWithPropertyList(plist: CFPropertyList?) -> Unmanaged<CGColor>? {
    guard let plist, let made = color(from: plist) else { return nil }
    return Unmanaged.passRetained(made)
}

@usableFromInline
internal func CGColorCopyPropertyList(color: CGColor?) -> Unmanaged<CFPropertyList>? {
    guard let color, let list = propertyList(of: color) else { return nil }
    return Unmanaged.passRetained(list as NSDictionary)
}

@_marker public protocol _CGColorSpaceCoding {}

extension _CGColorSpaceCoding where Self: CGColorSpace {
    public init(from decoder: any Decoder) throws {
        let list = try decodePropertyList(from: decoder)
        guard let space = colorSpace(from: list) else { throw unreadable(decoder) }
        self.init(replacement: space as! Self)
    }

    public func encode(to encoder: any Encoder) throws {
        try encodePropertyList(propertyList(of: self), to: encoder, value: self)
    }
}

extension CGColorSpace: @retroactive Codable, _CGColorSpaceCoding {}

extension CGColorSpace: @retroactive @unchecked Sendable {}

@_marker public protocol _CGColorCoding {}

extension _CGColorCoding where Self: CGColor {
    public init(from decoder: any Decoder) throws {
        let list = try decodePropertyList(from: decoder)
        guard let made = color(from: list) else { throw unreadable(decoder) }
        self.init(replacement: made as! Self)
    }

    public func encode(to encoder: any Encoder) throws {
        try encodePropertyList(propertyList(of: self), to: encoder, value: self)
    }
}

extension CGColor: @retroactive Codable, _CGColorCoding {}

extension CGColor: @retroactive @unchecked Sendable {}

extension CGImage: @retroactive @unchecked Sendable {}

extension CGInterpolationQuality: @retroactive Codable {}

extension CGInterpolationQuality: @retroactive CustomDebugStringConvertible {
    public var debugDescription: String {
        switch self {
        case .default: return "default"
        case .none: return "none"
        case .low: return "low"
        case .medium: return "medium"
        case .high: return "high"
        @unknown default: return "init(rawValue: \(rawValue))"
        }
    }
}
