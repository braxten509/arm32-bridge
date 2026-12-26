// Applies image effects to drawing on a canvas.
//
// Used by GraphicsContext when a drawing has filters.
// Uses Core Image and an offscreen Core Graphics surface.
//
// Main parts, in order: options, filter values, and applying them to drawings.

import CoreGraphics
import CoreImage
import Foundation
import UIKit

extension GraphicsContext {
    @frozen
    public struct FilterOptions: OptionSet, Sendable {
        public let rawValue: UInt32
        public init(rawValue: UInt32) { self.rawValue = rawValue }
        public static var linearColor: Self { return Self(rawValue: 1) }
    }

    @frozen
    public struct ShadowOptions: OptionSet, Sendable {
        public let rawValue: UInt32
        public init(rawValue: UInt32) { self.rawValue = rawValue }
        public static var shadowAbove: Self { return Self(rawValue: 1) }
        public static var shadowOnly: Self { return Self(rawValue: 2) }
        public static var invertsAlpha: Self { return Self(rawValue: 4) }
        public static var disablesGroup: Self { return Self(rawValue: 8) }
    }

    @frozen
    public struct BlurOptions: OptionSet, Sendable {
        public let rawValue: UInt32
        public init(rawValue: UInt32) { self.rawValue = rawValue }
        public static var opaque: Self { return Self(rawValue: 1) }
        public static var dithersResult: Self { return Self(rawValue: 2) }
    }

    public struct Filter {
        let apply: (CIImage, EnvironmentValues) -> CIImage

        private static func named(_ name: String, _ parameters: [String: Any] = [:]) -> Filter {
            return Filter { image, _ in passing(image, through: name, parameters) }
        }

        public static func brightness(_ amount: Double) -> Self {
            return named("CIColorControls", ["inputBrightness": amount])
        }
        public static func contrast(_ amount: Double) -> Self {
            return named("CIColorControls", ["inputContrast": amount])
        }
        public static func saturation(_ amount: Double) -> Self {
            return named("CIColorControls", ["inputSaturation": amount])
        }
        public static func grayscale(_ amount: Double) -> Self {
            return saturation(1 - min(1, max(0, amount)))
        }
        public static func hueRotation(_ angle: Angle) -> Self {
            return named("CIHueAdjust", ["inputAngle": angle.radians])
        }
        public static var luminanceToAlpha: Self { return named("CIMaskToAlpha") }

        public static func colorInvert(_ amount: Double = 1) -> Self {
            let amount = Float(min(1, max(0, amount)))
            var matrix = ColorMatrix()
            (matrix.r1, matrix.g2, matrix.b3) = (1 - 2 * amount, 1 - 2 * amount, 1 - 2 * amount)
            (matrix.r5, matrix.g5, matrix.b5) = (amount, amount, amount)
            return colorMatrix(matrix)
        }

        public static func blur(radius: CGFloat, options: BlurOptions = []) -> Self {
            return Filter { image, _ in
                let source = options.contains(.opaque) ? image.clampedToExtent() : image
                return passing(source, through: "CIGaussianBlur", ["inputRadius": max(0, radius)])
            }
        }

        public static func colorMatrix(_ matrix: ColorMatrix) -> Self {
            return colorMatrix(matrix, isPremultiplied: false)
        }

        public static func colorMatrix(_ matrix: ColorMatrix, isPremultiplied: Bool) -> Self {
            return Filter { image, _ in
                guard let filter = matrix.filter() else { return image }
                let source = isPremultiplied ? image.premultiplyingAlpha() : image
                filter.setValue(source, forKey: "inputImage")
                guard let picture = filter.outputImage else { return image }
                return isPremultiplied ? picture.unpremultiplyingAlpha() : picture
            }
        }

        public static func colorMultiply(_ color: Color) -> Self {
            return Filter { image, environment in
                let color = color.resolve(in: environment)
                var matrix = ColorMatrix()
                (matrix.r1, matrix.g2, matrix.b3, matrix.a4) = (color.red, color.green, color.blue, color.opacity)
                return colorMatrix(matrix).apply(image, environment)
            }
        }

        public static func alphaMultiply(_ color: Color) -> Self {
            return Filter { image, environment in
                return replaceColor(image, with: color.resolve(in: environment))
            }
        }

        public static func alphaThreshold(min minimum: Double, max maximum: Double = 1, color: Color = .black) -> Self {
            return Filter { image, environment in
                let limits = [min(1, max(0, minimum)), min(1, max(0, maximum))]
                let mask = passing(
                    image, through: "CIColorClamp",
                    [
                        "inputMinComponents": CIVector(x: 0, y: 0, z: 0, w: CGFloat(limits[0])),
                        "inputMaxComponents": CIVector(x: 1, y: 1, z: 1, w: CGFloat(limits[1])),
                    ])
                let width = Float(max(0.00001, limits[1] - limits[0]))
                var matrix = ColorMatrix()
                matrix.a4 = 1 / width
                matrix.a5 = -Float(limits[0]) / width
                return replaceColor(colorMatrix(matrix).apply(mask, environment), with: color.resolve(in: environment))
            }
        }

        public static func projectionTransform(_ matrix: ProjectionTransform) -> Self {
            return Filter { image, _ in
                let bounds = image.extent
                func corner(_ x: CGFloat, _ y: CGFloat) -> CIVector {
                    let point = matrix.moved(CGPoint(x: x, y: y))
                    return CIVector(x: point.x, y: point.y)
                }
                return passing(
                    image, through: "CIPerspectiveTransform",
                    [
                        "inputTopLeft": corner(bounds.left, bounds.bottom),
                        "inputTopRight": corner(bounds.right, bounds.bottom),
                        "inputBottomLeft": corner(bounds.left, bounds.top),
                        "inputBottomRight": corner(bounds.right, bounds.top),
                    ])
            }
        }

        public static func shadow(
            color: Color = Color(.sRGBLinear, white: 0, opacity: 0.33), radius: CGFloat, x: CGFloat = 0,
            y: CGFloat = 0, blendMode: BlendMode = .normal, options: ShadowOptions = []
        ) -> Self {
            return Filter { image, environment in
                var mask = image
                if options.contains(.invertsAlpha) {
                    var matrix = ColorMatrix()
                    matrix.a4 = -1
                    matrix.a5 = 1
                    mask = colorMatrix(matrix).apply(mask, environment)
                }
                let ink = replaceColor(mask, with: color.resolve(in: environment))
                let shifted = ink.transformed(by: .init(moving: x, -y))
                let shadow = blur(radius: radius).apply(shifted, environment)
                if options.contains(.shadowOnly) { return shadow }
                let name = canvasBlendFilter(blendMode)
                if options.contains(.shadowAbove) {
                    return name.map { passing(shadow, through: $0, ["inputBackgroundImage": image]) }
                        ?? shadow.composited(over: image)
                }
                return name.map { passing(image, through: $0, ["inputBackgroundImage": shadow]) }
                    ?? image.composited(over: shadow)
            }
        }
    }

    public mutating func addFilter(_ filter: Filter, options: FilterOptions = []) {
        makeUnique()
        storage.filters.append((filter, options))
    }

    func drawFiltered(_ draw: (CGContext) -> Void) {
        guard !storage.filters.isEmpty else { withCGContext(content: draw); return }
        let bounds = storage.bounds
        guard bounds.size.width > 0, bounds.size.height > 0 else { return }
        UIGraphicsBeginImageContextWithOptions(bounds.size, false, 1)
        defer { UIGraphicsEndImageContext() }
        guard let context = UIGraphicsGetCurrentContext() else { return }
        context.concatenate(transform)
        draw(context)
        guard let bitmap = UIGraphicsGetImageFromCurrentImageContext()?.cgImage else { return }
        let source = CIImage(cgImage: bitmap)
        let filters = storage.filters
        let result = filters.reduce(source) { $1.0.apply($0, environment) }
        let workingSpace =
            filters.contains { $0.1.contains(.linearColor) }
            ? CGColorSpace(name: CGColorSpace.linearSRGB) : CGColorSpaceCreateDeviceRGB()
        let renderer = CIContext(options: workingSpace.map { [.workingColorSpace: $0] })
        guard let picture = renderer.createCGImage(result, from: source.extent) else { return }
        var target = self
        target.transform = .identity
        target.withCGContext { context in
            UIGraphicsPushContext(context)
            defer { UIGraphicsPopContext() }
            UIImage(cgImage: picture).draw(in: bounds)
        }
    }
}

private func passing(_ image: CIImage, through name: String, _ parameters: [String: Any]) -> CIImage {
    var parameters = parameters
    parameters["inputImage"] = image
    return CIFilter(name: name, parameters: parameters)?.outputImage ?? image
}

private func replaceColor(_ image: CIImage, with color: Color.Resolved) -> CIImage {
    var matrix = ColorMatrix()
    (matrix.r1, matrix.g2, matrix.b3, matrix.a4) = (0, 0, 0, color.opacity)
    (matrix.r5, matrix.g5, matrix.b5) = (color.red, color.green, color.blue)
    guard let filter = matrix.filter() else { return image }
    filter.setValue(image, forKey: "inputImage")
    return filter.outputImage ?? image
}

private func canvasBlendFilter(_ mode: GraphicsContext.BlendMode) -> String? {
    switch mode.coreGraphics {
    case .multiply: return "CIMultiplyBlendMode"
    case .screen: return "CIScreenBlendMode"
    case .overlay: return "CIOverlayBlendMode"
    case .darken: return "CIDarkenBlendMode"
    case .lighten: return "CILightenBlendMode"
    case .colorDodge: return "CIColorDodgeBlendMode"
    case .colorBurn: return "CIColorBurnBlendMode"
    case .softLight: return "CISoftLightBlendMode"
    case .hardLight: return "CIHardLightBlendMode"
    case .difference: return "CIDifferenceBlendMode"
    case .exclusion: return "CIExclusionBlendMode"
    case .hue: return "CIHueBlendMode"
    case .saturation: return "CISaturationBlendMode"
    case .color: return "CIColorBlendMode"
    case .luminosity: return "CILuminosityBlendMode"
    default: return nil
    }
}
