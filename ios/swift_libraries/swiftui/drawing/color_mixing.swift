// Converts, mixes and keeps additional information about colors.
//
// Used by gradient stops and programs that resolve colors.
// Uses the linear color values from Color.
//
// Main parts, in order: color providers, interpolation, and high range colors.

import CoreGraphics
import Darwin
import Foundation
import UIKit

final class GraphicsColor: AnyColorBox {
    let color: CGColor

    init(_ color: CGColor) { self.color = color }
    override func resolved(_ environment: EnvironmentValues) -> Color.Resolved {
        return Color.Resolved(UIColor(cgColor: color))
    }
    override var fixed: Color.Resolved? { return resolved(EnvironmentValues()) }
    override var fixedGraphicsColor: CGColor? { return color }
    override func isEqual(to other: AnyColorBox) -> Bool { return (other as? GraphicsColor)?.color == color }
    override func hash(into hasher: inout Hasher) { hasher.combine(color) }
    override var words: String { return fixed?.description ?? "\(color)" }
}

private final class MixedColor: AnyColorBox {
    let first: Color
    let second: Color
    let fraction: Float
    let space: Gradient.ColorSpace

    init(_ first: Color, _ second: Color, _ fraction: Float, _ space: Gradient.ColorSpace) {
        (self.first, self.second, self.fraction, self.space) = (first, second, fraction, space)
    }
    override func resolved(_ environment: EnvironmentValues) -> Color.Resolved {
        return blendColor(first.resolve(in: environment), second.resolve(in: environment), fraction, space)
    }
    override var fixed: Color.Resolved? {
        guard let left = first.provider.fixed, let right = second.provider.fixed else { return nil }
        return blendColor(left, right, fraction, space)
    }
    override func isEqual(to other: AnyColorBox) -> Bool {
        guard let other = other as? MixedColor else { return false }
        return first == other.first && second == other.second && fraction == other.fraction && space == other.space
    }
    override func hash(into hasher: inout Hasher) {
        hasher.combine(first)
        hasher.combine(second)
        hasher.combine(fraction)
        hasher.combine(space)
    }
}

private final class HighRangeColor: AnyColorBox {
    let source: Color
    let amount: Float?
    init(_ source: Color, _ amount: Float?) { (self.source, self.amount) = (source, amount) }
    override func resolved(_ environment: EnvironmentValues) -> Color.Resolved {
        return source.resolve(in: environment)
    }
    override var fixed: Color.Resolved? { return source.provider.fixed }
    override var fixedGraphicsColor: CGColor? { return source.cgColor }
    override func headroom(_ environment: EnvironmentValues) -> Float? { return amount }
    override func isEqual(to other: AnyColorBox) -> Bool {
        guard let other = other as? HighRangeColor else { return false }
        return source == other.source && amount == other.amount
    }
    override func hash(into hasher: inout Hasher) { hasher.combine(source); hasher.combine(amount) }
    override var words: String { return source.description }
}

private final class ResolvedStyleColor<Style: ShapeStyle & Hashable>: AnyColorBox {
    let style: Style
    let convert: (Style.Resolved) -> Color.ResolvedHDR

    init(_ style: Style, _ convert: @escaping (Style.Resolved) -> Color.ResolvedHDR) {
        (self.style, self.convert) = (style, convert)
    }
    override func resolved(_ environment: EnvironmentValues) -> Color.Resolved {
        return convert(style.resolve(in: environment)).base
    }
    override func headroom(_ environment: EnvironmentValues) -> Float? {
        return convert(style.resolve(in: environment)).headroom
    }
    override func isEqual(to other: AnyColorBox) -> Bool { return (other as? ResolvedStyleColor)?.style == style }
    override func hash(into hasher: inout Hasher) { hasher.combine(style) }
}

private typealias ColorCoordinates = (Float, Float, Float)

private func perceptualCoordinates(_ color: Color.Resolved) -> ColorCoordinates {
    let (red, green, blue) = (color.linearRed, color.linearGreen, color.linearBlue)
    let long = cbrtf(0.41222147 * red + 0.53633254 * green + 0.05144599 * blue)
    let medium = cbrtf(0.21190350 * red + 0.68069955 * green + 0.10739696 * blue)
    let short = cbrtf(0.08830246 * red + 0.28171884 * green + 0.62997870 * blue)
    return (
        0.21045426 * long + 0.79361779 * medium - 0.00407205 * short,
        1.97799850 * long - 2.42859221 * medium + 0.45059371 * short,
        0.02590404 * long + 0.78277177 * medium - 0.80867577 * short
    )
}

private func linearCoordinates(_ value: ColorCoordinates) -> ColorCoordinates {
    let (light, greenRed, blueYellow) = value
    let longRoot = light + 0.39633778 * greenRed + 0.21580376 * blueYellow
    let mediumRoot = light - 0.10556135 * greenRed - 0.06385417 * blueYellow
    let shortRoot = light - 0.08948418 * greenRed - 1.29148555 * blueYellow
    let (long, medium, short) = (
        longRoot * longRoot * longRoot, mediumRoot * mediumRoot * mediumRoot, shortRoot * shortRoot * shortRoot
    )
    return (
        4.07674166 * long - 3.30771159 * medium + 0.23096993 * short,
        -1.26843800 * long + 2.60975740 * medium - 0.34131940 * short,
        -0.00419609 * long - 0.70341861 * medium + 1.70761470 * short
    )
}

func blendColor(
    _ first: Color.Resolved, _ second: Color.Resolved, _ fraction: Float, _ space: Gradient.ColorSpace
) -> Color.Resolved {
    if fraction <= 0 { return first }
    if fraction >= 1 { return second }
    let firstWeight = (1 - fraction) * first.opacity
    let secondWeight = fraction * second.opacity
    let alpha = firstWeight + secondWeight
    let proportion = alpha > 0 ? secondWeight / alpha : fraction
    func mix(_ left: Float, _ right: Float) -> Float { return left + (right - left) * proportion }
    if space.usesDevice {
        return Color.Resolved(
            red: mix(first.red, second.red), green: mix(first.green, second.green),
            blue: mix(first.blue, second.blue), opacity: alpha)
    }
    let left = perceptualCoordinates(first)
    let right = perceptualCoordinates(second)
    let result = linearCoordinates((mix(left.0, right.0), mix(left.1, right.1), mix(left.2, right.2)))
    return Color.Resolved(light: result.0, result.1, result.2, alpha)
}

extension Color {
    public func mix(with rhs: Color, by fraction: Double, in colorSpace: Gradient.ColorSpace = .perceptual) -> Color {
        guard fraction.isFinite, fraction > 0 else { return self }
        guard fraction < 1 else { return rhs }
        return Color(provider: MixedColor(self, rhs, Float(fraction), colorSpace))
    }
    public var gradient: AnyGradient {
        return AnyGradient(Gradient(colors: [mix(with: .white, by: 0.13), mix(with: .black, by: 0.13)]))
    }

    public func headroom(_ headroom: Double?) -> Color {
        return Color(provider: HighRangeColor(self, headroom.map { Float($0) }))
    }
    public func resolveHDR(in environment: EnvironmentValues) -> ResolvedHDR {
        return ResolvedHDR(resolve(in: environment), headroom: provider.headroom(environment))
    }
    public init(_ resolved: ResolvedHDR) {
        self.init(provider: HighRangeColor(Color(resolved.base), resolved.headroom))
    }
    public init<Style: ShapeStyle & Hashable>(_ color: Style) where Style.Resolved == Resolved {
        self.init(provider: ResolvedStyleColor(color) { ResolvedHDR($0) })
    }
    public init<Style: ShapeStyle & Hashable>(_ color: Style) where Style.Resolved == ResolvedHDR {
        self.init(provider: ResolvedStyleColor(color) { $0 })
    }

    @frozen
    public struct ResolvedHDR: Hashable, Codable, CustomStringConvertible, ShapeStyle, Animatable {
        @usableFromInline var base: Color.Resolved
        @usableFromInline var _headroom: Float
        public init(_ color: Color.Resolved, headroom: Float? = nil) {
            (base, _headroom) = (color, headroom ?? .nan)
        }
        public var headroom: Float? {
            get { return _headroom.isNaN ? nil : _headroom }
            set { _headroom = newValue ?? .nan }
        }
        public var linearRed: Float {
            get { return base.linearRed }
            set { base.linearRed = newValue }
        }
        public var linearGreen: Float {
            get { return base.linearGreen }
            set { base.linearGreen = newValue }
        }
        public var linearBlue: Float {
            get { return base.linearBlue }
            set { base.linearBlue = newValue }
        }
        public var red: Float {
            get { return base.red }
            set { base.red = newValue }
        }
        public var green: Float {
            get { return base.green }
            set { base.green = newValue }
        }
        public var blue: Float {
            get { return base.blue }
            set { base.blue = newValue }
        }
        public var opacity: Float {
            get { return base.opacity }
            set { base.opacity = newValue }
        }

        public var description: String { return base.description }
        public static func == (first: Self, second: Self) -> Bool {
            return first.base == second.base && first.headroom == second.headroom
        }
        public func hash(into hasher: inout Hasher) {
            hasher.combine(base)
            hasher.combine(headroom)
        }
        private enum CodingKeys: String, CodingKey { case base, headroom }
        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            self.init(
                try container.decode(Color.Resolved.self, forKey: .base),
                headroom: try container.decodeIfPresent(Float.self, forKey: .headroom))
        }
        public func encode(to encoder: any Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encode(base, forKey: .base)
            try container.encodeIfPresent(headroom, forKey: .headroom)
        }

        public struct _Animatable: VectorArithmetic, @unchecked Sendable {
            var color: Color.Resolved.AnimatableData
            var headroom: Float
            public static var zero: Self { return Self(color: .zero, headroom: 0) }
            public static func + (first: Self, second: Self) -> Self {
                return Self(color: first.color + second.color, headroom: first.headroom + second.headroom)
            }
            public static func - (first: Self, second: Self) -> Self {
                return Self(color: first.color - second.color, headroom: first.headroom - second.headroom)
            }
            public mutating func scale(by factor: Double) { color.scale(by: factor); headroom *= Float(factor) }
            public var magnitudeSquared: Double { return color.magnitudeSquared + Double(headroom * headroom) }
        }
        public var animatableData: _Animatable {
            get { return _Animatable(color: base.animatableData, headroom: headroom ?? 0) }
            set {
                base.animatableData = newValue.color
                headroom = newValue.headroom > 0 ? newValue.headroom : nil
            }
        }
        public func _apply(to shape: inout _ShapeStyle_Shape) { base._apply(to: &shape) }
    }
}
