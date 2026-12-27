// Builds the color matrices for common adjustments.
//
// Used by filter values that can be applied as a color matrix.
// Uses the same rows as the drawing and canvas color filters.
//
// Main parts, in order: matrix inputs, channel adjustments, luma adjustments, and filter values.

import CoreGraphics
import Darwin

extension _ColorMatrix {
    public init(_ matrix: ColorMatrix) {
        self.init([
            [matrix.r1, matrix.r2, matrix.r3, matrix.r4, matrix.r5],
            [matrix.g1, matrix.g2, matrix.g3, matrix.g4, matrix.g5],
            [matrix.b1, matrix.b2, matrix.b3, matrix.b4, matrix.b5],
            [matrix.a1, matrix.a2, matrix.a3, matrix.a4, matrix.a5],
        ])
    }

    public init(
        row1: (Float, Float, Float, Float, Float), row2: (Float, Float, Float, Float, Float),
        row3: (Float, Float, Float, Float, Float), row4: (Float, Float, Float, Float, Float)
    ) {
        func components(_ row: (Float, Float, Float, Float, Float)) -> [Float] {
            return [row.0, row.1, row.2, row.3, row.4]
        }
        self.init([components(row1), components(row2), components(row3), components(row4)])
    }

    public init(floatArray values: [Float]) {
        guard values.count == 20 else { self.init(); return }
        self.init((0..<4).map { Array(values[($0 * 5)..<(($0 + 1) * 5)]) })
    }

    public init(brightness: Double) {
        self.init()
        let shift = Float(brightness)
        (m15, m25, m35) = (shift, shift, shift)
    }

    public init(contrast: Double) {
        self.init()
        let slope = Float(contrast)
        let shift = (1 - slope) / 2
        (m11, m22, m33) = (slope, slope, slope)
        (m15, m25, m35) = (shift, shift, shift)
    }

    public init(colorInvert amount: Float) {
        self.init()
        let slope = 1 - 2 * amount
        (m11, m22, m33) = (slope, slope, slope)
        (m15, m25, m35) = (amount, amount, amount)
    }

    public init(colorMultiply color: Color.Resolved, premultiplied: Bool = false) {
        self.init()
        let alpha = premultiplied ? color.opacity : 1
        (m11, m22, m33, m44) = (color.red * alpha, color.green * alpha, color.blue * alpha, color.opacity)
    }

    public init(alphaMultiply color: Color.Resolved, premultiplied: Bool = false) {
        self.init()
        (m11, m22, m33, m44) = (0, 0, 0, color.opacity)
        if premultiplied {
            (m14, m24, m34) = (color.red * color.opacity, color.green * color.opacity, color.blue * color.opacity)
        } else {
            (m15, m25, m35) = (color.red, color.green, color.blue)
        }
    }

    public init(luminanceToAlpha: Void) {
        self.init()
        (m11, m22, m33) = (0, 0, 0)
        (m41, m42, m43, m44) = (0.2126, 0.7152, 0.0722, 0)
    }

    public init(colorMonochrome color: Color.Resolved, amount: Float = 1, bias: Float = 0) {
        let luma: [Float] = [0.2126, 0.7152, 0.0722]
        let tint = [color.red, color.green, color.blue]
        let rows = tint.enumerated().map { row -> [Float] in
            let weight = amount * row.element
            let channels = luma.enumerated().map { column in
                return weight * column.element + (row.offset == column.offset ? 1 - amount : 0)
            }
            return channels + [0, bias * weight]
        }
        self.init(rows + [[0, 0, 0, 1, 0]])
    }

    public init(hueRotation: Angle) {
        let cosine = Float(Swift._cos(hueRotation.radians))
        let sine = Float(Swift._sin(hueRotation.radians))
        let luma: [Float] = [0.213, 0.715, 0.072]
        let turn: [[Float]] = [
            [-0.213, -0.715, 0.928], [0.143, 0.140, -0.283], [-0.787, 0.715, 0.072],
        ]
        let rows = turn.enumerated().map { row -> [Float] in
            let channels = zip(luma, row.element).enumerated().map { column -> Float in
                let (light, rotation) = column.element
                let diagonal: Float = row.offset == column.offset ? 1 : 0
                return light + cosine * (diagonal - light) + sine * rotation
            }
            return channels + [0, 0]
        }
        self.init(rows + [[0, 0, 0, 1, 0]])
    }
}

/// A change to a finished picture, as SwiftUI names them among its own parts.
public enum GraphicsFilter {
    case blur(radius: CGFloat)
    case shadow(color: Color.Resolved, radius: CGFloat, offset: CGSize)
    case colorMatrix(_ColorMatrix)
    case colorMultiply(Color.Resolved)
    case colorMonochrome(Color.Resolved, amount: Float, bias: Float)
    case hueRotation(Angle)
    case saturation(Double)
    case grayscale(Double)
    case brightness(Double)
    case contrast(Double)
    case colorInvert(Float)
    case luminanceToAlpha
}

extension _ColorMatrix {
    /// The table that does what a filter does, or nothing for one that looks beyond a single pixel.
    public init?(_ filter: GraphicsFilter, premultiplied: Bool = false) {
        switch filter {
        case .blur, .shadow: return nil
        case let .colorMatrix(matrix): self = matrix
        case let .colorMultiply(color): self.init(colorMultiply: color, premultiplied: premultiplied)
        case let .colorMonochrome(color, amount, bias):
            self.init(colorMonochrome: color, amount: amount, bias: bias)
        case let .hueRotation(angle): self.init(hueRotation: angle)
        case let .saturation(amount): self.init(saturation: Float(amount))
        case let .grayscale(amount): self.init(saturation: Float(1 - amount))
        case let .brightness(amount): self.init(brightness: amount)
        case let .contrast(amount): self.init(contrast: amount)
        case let .colorInvert(amount): self.init(colorInvert: amount)
        case .luminanceToAlpha: self.init(luminanceToAlpha: ())
        }
    }

    private init(saturation amount: Float) {
        let luma: [Float] = [0.2126, 0.7152, 0.0722]
        let rows = (0..<3).map { row -> [Float] in
            let channels = luma.enumerated().map { column in
                return column.element * (1 - amount) + (row == column.offset ? amount : 0)
            }
            return channels + [0, 0]
        }
        self.init(rows + [[0, 0, 0, 1, 0]])
    }
}
