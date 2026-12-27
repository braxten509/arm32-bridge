// Colors, as programs name, mix and read them.
//
// Used by every view that shows one. Uses UIKit's colors, which know light and dark, and
// `ShapeStyle` from `shape_styles.swift`.
//
// Main parts, in order: a color with its numbers, the boxes behind `Color`, `Color` with its ways to
// be made, the named ones, and mixing.

import CoreGraphics
import Foundation
import UIKit

#if canImport(DeveloperToolsSupport)
    import DeveloperToolsSupport
#endif

/// The curve between a screen's numbers and the light they stand for.
private func lightFromScreen(_ value: Float) -> Float {
    let size = abs(value)
    return (size <= 0.04045 ? size / 12.92 : pow((size + 0.055) / 1.055, 2.4)) * (value < 0 ? -1 : 1)
}

private func screenFromLight(_ value: Float) -> Float {
    let size = abs(value)
    return (size <= 0.0031308 ? size * 12.92 : 1.055 * pow(size, 1 / 2.4) - 0.055) * (value < 0 ? -1 : 1)
}

@usableFromInline
package class AnyColorBox {
    func resolved(_ environment: EnvironmentValues) -> Color.Resolved { fatalError("a color without numbers") }
    func uiColor(_ environment: EnvironmentValues) -> UIColor { return resolved(environment).uiColor }
    /// The one color, if it is the same everywhere.
    var fixed: Color.Resolved? { return nil }
    var fixedGraphicsColor: CGColor? { return fixed?.cgColor }
    func headroom(_ environment: EnvironmentValues) -> Float? { return nil }
    func isEqual(to other: AnyColorBox) -> Bool { return self === other }
    func hash(into hasher: inout Hasher) { hasher.combine(ObjectIdentifier(self)) }
    var words: String { return "\(type(of: self))" }
}

private final class FixedColor: AnyColorBox {
    private let color: Color.Resolved
    init(_ color: Color.Resolved) { self.color = color }
    override func resolved(_ environment: EnvironmentValues) -> Color.Resolved { return color }
    override var fixed: Color.Resolved? { return color }
    override func isEqual(to other: AnyColorBox) -> Bool { return (other as? FixedColor)?.color == color }
    override func hash(into hasher: inout Hasher) { hasher.combine(color) }
    override var words: String { return color.description }
}

/// One of UIKit's own, which may differ between light and dark.
private final class SystemColor: AnyColorBox {
    private let color: UIColor
    private let name: String?
    init(_ color: UIColor, _ name: String? = nil) { (self.color, self.name) = (color, name) }

    override func uiColor(_ environment: EnvironmentValues) -> UIColor {
        return color.resolvedColor(with: environment.traits)
    }
    override func resolved(_ environment: EnvironmentValues) -> Color.Resolved {
        return Color.Resolved(uiColor(environment))
    }
    override func isEqual(to other: AnyColorBox) -> Bool { return (other as? SystemColor)?.color == color }
    override func hash(into hasher: inout Hasher) { hasher.combine(color) }
    override var words: String { return name ?? color.description }
}

/// A color worked out from others.
private final class ChangedColor: AnyColorBox {
    private let parts: [Color]
    private let amount: Double
    private let change: ([Color.Resolved], Double) -> Color.Resolved
    init(_ parts: [Color], _ amount: Double, _ change: @escaping ([Color.Resolved], Double) -> Color.Resolved) {
        (self.parts, self.amount, self.change) = (parts, amount, change)
    }
    override func resolved(_ environment: EnvironmentValues) -> Color.Resolved {
        return change(parts.map { $0.resolve(in: environment) }, amount)
    }
    override var fixed: Color.Resolved? {
        let known = parts.compactMap { $0.provider.fixed }
        return known.count == parts.count ? change(known, amount) : nil
    }
    override func isEqual(to other: AnyColorBox) -> Bool {
        guard let other = other as? ChangedColor else { return false }
        return other.parts == parts && other.amount == amount
    }
    override func hash(into hasher: inout Hasher) {
        hasher.combine(parts)
        hasher.combine(amount)
    }
    override var words: String { return "\(Int((amount * 100).rounded()))% \(parts.first?.description ?? "")" }
}

@frozen
public struct Color: Hashable, CustomStringConvertible, @unchecked Sendable {
    package var provider: AnyColorBox

    init(provider: AnyColorBox) { self.provider = provider }

    public enum RGBColorSpace: Hashable {
        case sRGB
        case sRGBLinear
        case displayP3
    }

    /// The light a color gives off, in numbers.
    @frozen
    public struct Resolved: Hashable, CustomStringConvertible, Codable, Sendable {
        public var linearRed: Float
        public var linearGreen: Float
        public var linearBlue: Float
        public var opacity: Float

        init(light red: Float, _ green: Float, _ blue: Float, _ opacity: Float) {
            (linearRed, linearGreen, linearBlue, self.opacity) = (red, green, blue, opacity)
        }

        public init(
            colorSpace: RGBColorSpace = .sRGB, red: Float, green: Float, blue: Float, opacity: Float = 1
        ) {
            switch colorSpace {
            case .sRGBLinear: self.init(light: red, green, blue, opacity)
            case .sRGB:
                self.init(light: lightFromScreen(red), lightFromScreen(green), lightFromScreen(blue), opacity)
            case .displayP3:
                let (red, green, blue) = (lightFromScreen(red), lightFromScreen(green), lightFromScreen(blue))
                self.init(
                    light: 1.2249402 * red - 0.2249402 * green, -0.0420570 * red + 1.0420570 * green,
                    -0.0196376 * red - 0.0786361 * green + 1.0982736 * blue, opacity)
            }
        }

        init(_ color: UIColor) {
            var (red, green, blue, opacity): (CGFloat, CGFloat, CGFloat, CGFloat) = (0, 0, 0, 0)
            color.getRed(&red, green: &green, blue: &blue, alpha: &opacity)
            self.init(red: Float(red), green: Float(green), blue: Float(blue), opacity: Float(opacity))
        }

        public var red: Float {
            get { return screenFromLight(linearRed) }
            set { linearRed = lightFromScreen(newValue) }
        }
        public var green: Float {
            get { return screenFromLight(linearGreen) }
            set { linearGreen = lightFromScreen(newValue) }
        }
        public var blue: Float {
            get { return screenFromLight(linearBlue) }
            set { linearBlue = lightFromScreen(newValue) }
        }

        var uiColor: UIColor {
            return UIColor(red: CGFloat(red), green: CGFloat(green), blue: CGFloat(blue), alpha: CGFloat(opacity))
        }
        public var cgColor: CGColor { return uiColor.cgColor }

        public var description: String {
            let numbers = [red, green, blue, opacity].map { value -> String in
                let byte = Int((min(max(value, 0), 1) * 255).rounded())
                return (byte < 16 ? "0" : "") + String(byte, radix: 16, uppercase: true)
            }
            return "#" + numbers.joined()
        }
    }

    public init(_ colorSpace: RGBColorSpace = .sRGB, red: Double, green: Double, blue: Double, opacity: Double = 1) {
        self.init(
            Resolved(
                colorSpace: colorSpace, red: Float(red), green: Float(green), blue: Float(blue),
                opacity: Float(opacity)))
    }

    public init(_ colorSpace: RGBColorSpace = .sRGB, white: Double, opacity: Double = 1) {
        self.init(colorSpace, red: white, green: white, blue: white, opacity: opacity)
    }

    public init(hue: Double, saturation: Double, brightness: Double, opacity: Double = 1) {
        let color = UIColor(
            hue: CGFloat(hue), saturation: CGFloat(saturation), brightness: CGFloat(brightness),
            alpha: CGFloat(opacity))
        self.init(Resolved(color))
    }

    public init(_ resolved: Resolved) { provider = FixedColor(resolved) }
    public init(_ name: String, bundle: Bundle? = nil) {
        provider = SystemColor(UIColor(named: name, in: bundle, compatibleWith: nil) ?? .clear, name)
    }
    public init(cgColor: CGColor) { provider = GraphicsColor(cgColor) }
    public init(_ cgColor: CGColor) { self.init(cgColor: cgColor) }
    public init(uiColor: UIColor) { provider = SystemColor(uiColor) }
    public init(_ color: UIColor) { self.init(uiColor: color) }

    public func resolve(in environment: EnvironmentValues) -> Resolved { return provider.resolved(environment) }
    public var cgColor: CGColor? { return provider.fixedGraphicsColor }
    public var description: String { return provider.words }
    public static func == (first: Color, second: Color) -> Bool { return first.provider.isEqual(to: second.provider) }
    public func hash(into hasher: inout Hasher) { provider.hash(into: &hasher) }

    public func opacity(_ opacity: Double) -> Color {
        return Color(
            provider: ChangedColor([self], opacity) { colors, amount in
                var color = colors[0]
                color.opacity *= Float(amount)
                return color
            })
    }
}

extension Color {
    private static func system(_ color: UIColor, _ name: String) -> Color {
        return Color(provider: SystemColor(color, name))
    }

    public static let red = system(.systemRed, "red")
    public static let orange = system(.systemOrange, "orange")
    public static let yellow = system(.systemYellow, "yellow")
    public static let green = system(.systemGreen, "green")
    public static let mint = system(.systemMint, "mint")
    public static let teal = system(.systemTeal, "teal")
    public static let cyan = system(.systemCyan, "cyan")
    public static let blue = system(.systemBlue, "blue")
    public static let indigo = system(.systemIndigo, "indigo")
    public static let purple = system(.systemPurple, "purple")
    public static let pink = system(.systemPink, "pink")
    public static let brown = system(.systemBrown, "brown")
    public static let white = Color(white: 1)
    public static let gray = system(.systemGray, "gray")
    public static let black = Color(white: 0)
    public static let clear = Color(white: 0, opacity: 0)
    public static let primary = system(.label, "primary")
    public static let secondary = system(.secondaryLabel, "secondary")
    public static var accentColor: Color {
        return system(UIColor(named: "AccentColor") ?? .systemBlue, "accentColor")
    }
}

extension EnvironmentValues {
    /// The settings UIKit picks its colors by.
    var traits: UITraitCollection {
        return UITraitCollection(userInterfaceStyle: colorScheme == .dark ? .dark : .light)
    }
}

/// A color as a view fills all the room it is offered.
extension Color: View {
    public typealias Body = Never
    nonisolated public static func _makeView(view: _GraphValue<Color>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let shown = inputs.node.kept["view"] as? UIView ?? UIView()
            inputs.node.kept["view"] = shown
            let color = moved(view.value.resolve(in: inputs.environment), inputs, "color")
            shown.backgroundColor = color.uiColor
            shown.isUserInteractionEnabled = false
            return _ViewOutputs { [.filling(shown, inputs)] }
        }
    }
}

#if canImport(DeveloperToolsSupport)
extension Color {
    public init(_ resource: ColorResource) { self.init(resource.name, bundle: resource.bundle) }
}
#endif

extension Color {
    @usableFromInline
    func _linearScale(_ factor: Float) -> Color {
        return Color(provider: ChangedColor([self], Double(factor)) { colors, amount in
            let base = colors[0]
            let scale = Float(amount)
            return Resolved(
                light: base.linearRed * scale, base.linearGreen * scale, base.linearBlue * scale, base.opacity)
        })
    }
}
