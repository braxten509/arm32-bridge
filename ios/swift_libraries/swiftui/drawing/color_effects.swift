// Changes the colors of a finished group of views: brighter, grayer, turned, multiplied, or by any table.
//
// Used by the color modifiers of views, and by `drawing_effects.swift` for its blur.
// Uses Core Animation's layer filters, `drawingGroup`, and the animated values of `movement/`.
//
// Main parts, in order: layer filters, the color table, effects with one number, effects without any,
// effects that first look up their color, and the modifiers.

import CoreGraphics
import Foundation
import QuartzCore
import UIKit

/// One of Core Animation's own filters, by its name there; `nil` where there is none.
func layerFilter(_ name: String, _ values: [String: Any] = [:]) -> NSObject? {
    let maker = NSSelectorFromString("filterWithType:")
    guard let kind = NSClassFromString("CAFilter") as? NSObject.Type, kind.responds(to: maker),
        let filter = kind.perform(maker, with: name)?.takeUnretainedValue() as? NSObject
    else { return nil }
    values.forEach { filter.setValue($1, forKey: $0) }
    return filter
}

/// `body` drawn as one group that Core Animation then changes with `filters`.
func filtered(
    _ body: (_Graph, _ViewInputs) -> _ViewOutputs, _ inputs: _ViewInputs, _ filters: [NSObject?]
) -> _ViewOutputs {
    return drawingGroup(body(_Graph(), inputs), inputs) { view in
        view.layer.filters = filters.compactMap { $0 }
    }
}

/// What each new color takes from the old red, green, blue and opacity, and what is added.
@frozen
public struct _ColorMatrix: Equatable, Codable, Sendable, BitwiseCopyable {
    public var m11: Float = 1, m12: Float = 0, m13: Float = 0, m14: Float = 0, m15: Float = 0
    public var m21: Float = 0, m22: Float = 1, m23: Float = 0, m24: Float = 0, m25: Float = 0
    public var m31: Float = 0, m32: Float = 0, m33: Float = 1, m34: Float = 0, m35: Float = 0
    public var m41: Float = 0, m42: Float = 0, m43: Float = 0, m44: Float = 1, m45: Float = 0

    @inlinable public init() {}

    /// The table that multiplies by `color`.
    public init(color: Color, in environment: EnvironmentValues) {
        let color = color.resolve(in: environment)
        (m11, m22, m33, m44) = (color.red, color.green, color.blue, color.opacity)
    }

    init(_ rows: [[Float]]) {
        (m11, m12, m13, m14, m15) = (rows[0][0], rows[0][1], rows[0][2], rows[0][3], rows[0][4])
        (m21, m22, m23, m24, m25) = (rows[1][0], rows[1][1], rows[1][2], rows[1][3], rows[1][4])
        (m31, m32, m33, m34, m35) = (rows[2][0], rows[2][1], rows[2][2], rows[2][3], rows[2][4])
        (m41, m42, m43, m44, m45) = (rows[3][0], rows[3][1], rows[3][2], rows[3][3], rows[3][4])
    }

    var rows: [[Float]] {
        return [
            [m11, m12, m13, m14, m15], [m21, m22, m23, m24, m25], [m31, m32, m33, m34, m35],
            [m41, m42, m43, m44, m45],
        ]
    }

    /// The table that does what `b` does and then what `a` does.
    public static func * (a: _ColorMatrix, b: _ColorMatrix) -> _ColorMatrix {
        let (first, second) = (b.rows, a.rows)
        return _ColorMatrix(
            second.map { row in
                (0..<5).map { column in
                    let sum = (0..<4).reduce(Float(0)) { $0 + row[$1] * first[$1][column] }
                    return column == 4 ? sum + row[4] : sum
                }
            })
    }

    var filter: NSObject? { return layerFilter("colorMatrix", ["inputColorMatrix": rows.flatMap { $0 }]) }
}

/// A color effect with one number, which can move.
protocol NumberedColorEffect: ViewModifier, Animatable where Body == Never {
    nonisolated var filter: NSObject? { get }
}

extension NumberedColorEffect {
    nonisolated static func drawn(
        _ value: Self, _ inputs: _ViewInputs, _ body: (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return filtered(body, inputs, [moved(value, inputs, "color effect").filter])
    }
}

@frozen
nonisolated public struct _BrightnessEffect: NumberedColorEffect, Equatable, Sendable, BitwiseCopyable {
    public var amount: Double
    public typealias Body = Never
    @inlinable nonisolated public init(amount: Double) { self.amount = amount }
    nonisolated public var animatableData: Double {
        get { return amount }
        set { amount = newValue }
    }
    var filter: NSObject? { return layerFilter("colorBrightness", ["inputAmount": amount]) }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return drawn(modifier.value, inputs, body) }
}

@frozen
nonisolated public struct _ContrastEffect: NumberedColorEffect, Equatable, Sendable, BitwiseCopyable {
    public var amount: Double
    public typealias Body = Never
    @inlinable nonisolated public init(amount: Double) { self.amount = amount }
    nonisolated public var animatableData: Double {
        get { return amount }
        set { amount = newValue }
    }
    var filter: NSObject? { return layerFilter("colorContrast", ["inputAmount": amount]) }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return drawn(modifier.value, inputs, body) }
}

@frozen
nonisolated public struct _SaturationEffect: NumberedColorEffect, Equatable, Sendable, BitwiseCopyable {
    public var amount: Double
    public typealias Body = Never
    @inlinable nonisolated public init(amount: Double) { self.amount = amount }
    nonisolated public var animatableData: Double {
        get { return amount }
        set { amount = newValue }
    }
    var filter: NSObject? { return layerFilter("colorSaturate", ["inputAmount": amount]) }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return drawn(modifier.value, inputs, body) }
}

@frozen
nonisolated public struct _GrayscaleEffect: NumberedColorEffect, Equatable, Sendable, BitwiseCopyable {
    public var amount: Double
    public typealias Body = Never
    @inlinable nonisolated public init(amount: Double) { self.amount = amount }
    nonisolated public var animatableData: Double {
        get { return amount }
        set { amount = newValue }
    }
    var filter: NSObject? {
        return layerFilter("colorMonochrome", ["inputColor": UIColor.white.cgColor, "inputAmount": amount])
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return drawn(modifier.value, inputs, body) }
}

@frozen
nonisolated public struct _HueRotationEffect: NumberedColorEffect, Equatable, Sendable, BitwiseCopyable {
    public var angle: Angle
    public typealias Body = Never
    @inlinable nonisolated public init(angle: Angle) { self.angle = angle }
    nonisolated public var animatableData: Angle.AnimatableData {
        get { return angle.animatableData }
        set { angle.animatableData = newValue }
    }
    var filter: NSObject? { return layerFilter("colorHueRotate", ["inputAngle": angle.radians]) }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return drawn(modifier.value, inputs, body) }
}

@frozen
public struct _ColorInvertEffect: ViewModifier, Animatable, Equatable, Sendable, BitwiseCopyable {
    public typealias Body = Never
    public typealias AnimatableData = EmptyAnimatableData
    @inlinable nonisolated public init() {}

    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return filtered(body, inputs, [layerFilter("colorInvert")]) }
}

@frozen
public struct _LuminanceToAlphaEffect: ViewModifier, Animatable, Equatable, Sendable, BitwiseCopyable {
    public typealias Body = Never
    public typealias AnimatableData = EmptyAnimatableData
    @inlinable nonisolated public init() {}

    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return filtered(body, inputs, [layerFilter("luminanceToAlpha")]) }
}

@frozen
public struct _ColorMatrixEffect: ViewModifier, Animatable, Sendable, BitwiseCopyable {
    public var matrix: _ColorMatrix
    public typealias Body = Never
    public typealias AnimatableData = EmptyAnimatableData
    @inlinable public init(matrix: _ColorMatrix) { self.matrix = matrix }

    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return filtered(body, inputs, [modifier.value.matrix.filter]) }
}

/// One table for what a material's foreground shows, one for the rest.
@frozen
nonisolated public struct _ForegroundLayerColorMatrixEffect: ViewModifier, Sendable, BitwiseCopyable {
    public var foreground: _ColorMatrix
    public var background: _ColorMatrix
    public typealias Body = Never
    @inlinable
    nonisolated public init(foreground: _ColorMatrix = .init(), background: _ColorMatrix = .init()) {
        (self.foreground, self.background) = (foreground, background)
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return filtered(body, inputs, [modifier.value.foreground.filter]) }
}

@frozen
public struct _ColorMultiplyEffect: EnvironmentalModifier, Equatable {
    public var color: Color
    public typealias Body = Never
    public typealias ResolvedModifier = _Resolved
    @inlinable nonisolated public init(color: Color) { self.color = color }

    nonisolated public func resolve(in environment: EnvironmentValues) -> _Resolved {
        return _Resolved(color: color.resolve(in: environment))
    }
    nonisolated public static var _requiresMainThread: Bool { return false }
    @usableFromInline var _requiresMainThread: Bool { return false }

    nonisolated public struct _Resolved: ViewModifier, Animatable {
        var color: Color.Resolved
        public typealias Body = Never
        public typealias AnimatableData = Color.Resolved.AnimatableData
        nonisolated public var animatableData: AnimatableData {
            get { return color.animatableData }
            set { color.animatableData = newValue }
        }

        nonisolated public static func _makeView(
            modifier: _GraphValue<Self>, inputs: _ViewInputs,
            body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
        ) -> _ViewOutputs {
            let color = moved(modifier.value, inputs, "color effect").color
            return filtered(body, inputs, [layerFilter("multiplyColor", ["inputColor": color.cgColor])])
        }
    }
}

@frozen
public struct _ColorMonochromeEffect: EnvironmentalModifier {
    public var color: Color
    public var amount: Double
    public var bias: Double
    public typealias Body = Never
    public typealias ResolvedModifier = _Resolved
    @inlinable
    public init(color: Color, amount: Double = 1, bias: Double = 0) {
        self.color = color
        self.bias = bias
        self.amount = amount
    }

    nonisolated public func resolve(in environment: EnvironmentValues) -> _Resolved {
        return _Resolved(color: color.resolve(in: environment), amount: Float(amount), bias: Float(bias))
    }
    nonisolated public static var _requiresMainThread: Bool { return false }
    @usableFromInline var _requiresMainThread: Bool { return false }

    nonisolated public struct _Resolved: ViewModifier, Animatable {
        var color: Color.Resolved
        var amount: Float
        var bias: Float
        public typealias Body = Never
        public typealias AnimatableData = AnimatablePair<
            Float,
            AnimatablePair<Float, AnimatablePair<Float, AnimatablePair<Float, AnimatablePair<Float, Float>>>>
        >
        nonisolated public var animatableData: AnimatableData {
            get {
                let parts = color.animatableData
                let (red, green) = (parts.first, parts.second.first)
                let (blue, opacity) = (parts.second.second.first, parts.second.second.second)
                return .init(red, .init(green, .init(blue, .init(opacity, .init(amount, bias)))))
            }
            set {
                let rest = newValue.second.second.second
                color.animatableData = .init(
                    newValue.first, .init(newValue.second.first, .init(newValue.second.second.first, rest.first)))
                (amount, bias) = (rest.second.first, rest.second.second)
            }
        }

        nonisolated public static func _makeView(
            modifier: _GraphValue<Self>, inputs: _ViewInputs,
            body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
        ) -> _ViewOutputs {
            let shown = moved(modifier.value, inputs, "color effect")
            let values: [String: Any] = [
                "inputColor": shown.color.cgColor, "inputAmount": shown.amount, "inputBias": shown.bias,
            ]
            return filtered(body, inputs, [layerFilter("colorMonochrome", values)])
        }
    }
}

@frozen
public struct _AlphaThresholdEffect: EnvironmentalModifier {
    public var color: Color
    public var amount: Double
    public typealias Body = Never
    public typealias ResolvedModifier = _Resolved
    public init(color: Color = .black, amount: Double = 0.5) {
        self.color = color
        self.amount = amount
    }

    nonisolated public func resolve(in environment: EnvironmentValues) -> _Resolved {
        return _Resolved(color: color.resolve(in: environment), amount: Float(amount))
    }
    nonisolated public static var _requiresMainThread: Bool { return false }

    nonisolated public struct _Resolved: ViewModifier, Animatable {
        var color: Color.Resolved
        var amount: Float
        public typealias Body = Never
        public typealias AnimatableData = AnimatablePair<
            Float, AnimatablePair<Float, AnimatablePair<Float, AnimatablePair<Float, Float>>>
        >
        nonisolated public var animatableData: AnimatableData {
            get {
                let parts = color.animatableData
                let (red, green) = (parts.first, parts.second.first)
                let (blue, opacity) = (parts.second.second.first, parts.second.second.second)
                return .init(red, .init(green, .init(blue, .init(opacity, amount))))
            }
            set {
                let rest = newValue.second.second.second
                color.animatableData = .init(
                    newValue.first, .init(newValue.second.first, .init(newValue.second.second.first, rest.first)))
                amount = rest.second
            }
        }

        nonisolated public static func _makeView(
            modifier: _GraphValue<Self>, inputs: _ViewInputs,
            body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
        ) -> _ViewOutputs {
            let shown = moved(modifier.value, inputs, "color effect")
            let values: [String: Any] = ["inputColor": shown.color.cgColor, "inputAmount": shown.amount]
            return filtered(body, inputs, [layerFilter("alphaThreshold", values)])
        }
    }
}

extension View {
    nonisolated public func brightness(_ amount: Double) -> some View {
        return modifier(_BrightnessEffect(amount: amount))
    }
    nonisolated public func contrast(_ amount: Double) -> some View { return modifier(_ContrastEffect(amount: amount)) }
    nonisolated public func saturation(_ amount: Double) -> some View {
        return modifier(_SaturationEffect(amount: amount))
    }
    nonisolated public func grayscale(_ amount: Double) -> some View {
        return modifier(_GrayscaleEffect(amount: amount))
    }
    nonisolated public func hueRotation(_ angle: Angle) -> some View {
        return modifier(_HueRotationEffect(angle: angle))
    }
    nonisolated public func colorInvert() -> some View { return modifier(_ColorInvertEffect()) }
    nonisolated public func luminanceToAlpha() -> some View { return modifier(_LuminanceToAlphaEffect()) }
    nonisolated public func colorMultiply(_ color: Color) -> some View {
        return modifier(_ColorMultiplyEffect(color: color))
    }
    nonisolated public func _colorMatrix(_ matrix: _ColorMatrix) -> some View {
        return modifier(_ColorMatrixEffect(matrix: matrix))
    }
    nonisolated public func _colorMonochrome(_ color: Color, amount: Double = 1, bias: Double = 0) -> some View {
        return modifier(_ColorMonochromeEffect(color: color, amount: amount, bias: bias))
    }
}
