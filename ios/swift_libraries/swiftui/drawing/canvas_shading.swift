// Describes the paint a canvas can lay inside an outline.
//
// Used by GraphicsContext fills and strokes.
// Uses shape styles and gradient stops.
//
// Main parts, in order: blend modes, options, and resolved shades.

import CoreGraphics

extension GraphicsContext {
    @frozen
    public struct BlendMode: RawRepresentable, Equatable, Sendable {
        public let rawValue: Int32
        public init(rawValue: Int32) { self.rawValue = rawValue }
        private init(_ mode: CGBlendMode) { self.init(rawValue: mode.rawValue) }
        var coreGraphics: CGBlendMode { return CGBlendMode(rawValue: rawValue) ?? .normal }

        public static var normal: Self { return Self(.normal) }
        public static var multiply: Self { return Self(.multiply) }
        public static var screen: Self { return Self(.screen) }
        public static var overlay: Self { return Self(.overlay) }
        public static var darken: Self { return Self(.darken) }
        public static var lighten: Self { return Self(.lighten) }
        public static var colorDodge: Self { return Self(.colorDodge) }
        public static var colorBurn: Self { return Self(.colorBurn) }
        public static var softLight: Self { return Self(.softLight) }
        public static var hardLight: Self { return Self(.hardLight) }
        public static var difference: Self { return Self(.difference) }
        public static var exclusion: Self { return Self(.exclusion) }
        public static var hue: Self { return Self(.hue) }
        public static var saturation: Self { return Self(.saturation) }
        public static var color: Self { return Self(.color) }
        public static var luminosity: Self { return Self(.luminosity) }
        public static var clear: Self { return Self(.clear) }
        public static var copy: Self { return Self(.copy) }
        public static var sourceIn: Self { return Self(.sourceIn) }
        public static var sourceOut: Self { return Self(.sourceOut) }
        public static var sourceAtop: Self { return Self(.sourceAtop) }
        public static var destinationOver: Self { return Self(.destinationOver) }
        public static var destinationIn: Self { return Self(.destinationIn) }
        public static var destinationOut: Self { return Self(.destinationOut) }
        public static var destinationAtop: Self { return Self(.destinationAtop) }
        public static var xor: Self { return Self(.xor) }
        public static var plusDarker: Self { return Self(.plusDarker) }
        public static var plusLighter: Self { return Self(.plusLighter) }
    }

    @frozen
    public struct ClipOptions: OptionSet, Sendable {
        public let rawValue: UInt32
        public init(rawValue: UInt32) { self.rawValue = rawValue }
        public static var inverse: Self { return Self(rawValue: 1) }
    }

    @frozen
    public struct GradientOptions: OptionSet, Sendable {
        public let rawValue: UInt32
        public init(rawValue: UInt32) { self.rawValue = rawValue }
        public static var linearColor: Self { return Self(rawValue: 1) }
        public static var `repeat`: Self { return Self(rawValue: 2) }
        public static var mirror: Self { return Self(rawValue: 4) }
    }

    public struct Shading {
        let resolve: (EnvironmentValues) -> ShapePaint

        public static func style<Style: ShapeStyle>(_ style: Style) -> Shading {
            return Shading { style.paint(in: $0) }
        }
        public static var foreground: Shading { return style(ForegroundStyle()) }
        public static var backdrop: Shading { return style(BackgroundStyle()) }
        public static func color(_ color: Color) -> Shading { return style(color) }
        public static func color(
            _ colorSpace: Color.RGBColorSpace = .sRGB, red: Double, green: Double, blue: Double, opacity: Double = 1
        ) -> Shading {
            return color(Color(colorSpace, red: red, green: green, blue: blue, opacity: opacity))
        }
        public static func color(
            _ colorSpace: Color.RGBColorSpace = .sRGB, white: Double, opacity: Double = 1
        ) -> Shading {
            return color(Color(colorSpace, white: white, opacity: opacity))
        }

        public static func palette(_ array: [Shading]) -> Shading {
            return Shading { environment in
                return array.first?.resolve(environment) ?? ShapePaint()
            }
        }

        public static func linearGradient(
            _ gradient: Gradient, startPoint: CGPoint, endPoint: CGPoint, options: GradientOptions = []
        ) -> Shading {
            return linearGradient(AnyGradient(gradient), startPoint: startPoint, endPoint: endPoint, options: options)
        }
        public static func linearGradient(
            _ gradient: AnyGradient, startPoint: CGPoint, endPoint: CGPoint, options: GradientOptions = []
        ) -> Shading {
            return Shading { environment in
                let stops = GradientStops(gradient.provider.gradient, gradient.provider.space, environment)
                return ShapePaint(draw: { context, bounds in
                    let horizontal = endPoint.x - startPoint.x
                    let vertical = endPoint.y - startPoint.y
                    let squared = horizontal * horizontal + vertical * vertical
                    guard squared > 0, options.contains(.repeat) || options.contains(.mirror) else {
                        stops.linear(context, startPoint, endPoint)
                        return
                    }
                    let corners = [
                        CGPoint(x: bounds.left, y: bounds.top), CGPoint(x: bounds.right, y: bounds.top),
                        CGPoint(x: bounds.left, y: bounds.bottom), CGPoint(x: bounds.right, y: bounds.bottom),
                    ]
                    let fractions = corners.map {
                        (($0.x - startPoint.x) * horizontal + ($0.y - startPoint.y) * vertical) / squared
                    }
                    guard let lower = fractions.min(), let upper = fractions.max(),
                        lower.isFinite, upper.isFinite, abs(lower) < 4096, abs(upper) < 4096
                    else { return }
                    let repeatStops = stops.repeating(
                        from: Int(lower.rounded(.down)), to: Int(upper.rounded(.up)), mirror: options.contains(.mirror))
                    let first = pathMix(startPoint, endPoint, lower.rounded(.down))
                    let last = pathMix(startPoint, endPoint, upper.rounded(.up))
                    repeatStops.linear(context, first, last)
                })
            }
        }

        public static func radialGradient(
            _ gradient: Gradient, center: CGPoint, startRadius: CGFloat, endRadius: CGFloat,
            options: GradientOptions = []
        ) -> Shading {
            return radialGradient(
                AnyGradient(gradient), center: center, startRadius: startRadius,
                endRadius: endRadius, options: options)
        }
        public static func radialGradient(
            _ gradient: AnyGradient, center: CGPoint, startRadius: CGFloat, endRadius: CGFloat,
            options: GradientOptions = []
        ) -> Shading {
            return radialGradient(
                gradient, startCenter: center, startRadius: startRadius,
                endCenter: center, endRadius: endRadius, options: options)
        }
        public static func radialGradient(
            _ gradient: Gradient, startCenter: CGPoint, startRadius: CGFloat, endCenter: CGPoint, endRadius: CGFloat,
            options: GradientOptions = []
        ) -> Shading {
            return radialGradient(
                AnyGradient(gradient), startCenter: startCenter, startRadius: startRadius,
                endCenter: endCenter, endRadius: endRadius, options: options)
        }
        public static func radialGradient(
            _ gradient: AnyGradient, startCenter: CGPoint, startRadius: CGFloat, endCenter: CGPoint,
            endRadius: CGFloat, options: GradientOptions = []
        ) -> Shading {
            return Shading { environment in
                let stops = GradientStops(gradient.provider.gradient, gradient.provider.space, environment)
                return ShapePaint(draw: { context, _ in
                    stops.radial(context, startCenter, startRadius, endRadius, endCenter: endCenter)
                })
            }
        }

        public static func conicGradient(
            _ gradient: Gradient, center: CGPoint, angle: Angle = .zero, options: GradientOptions = []
        ) -> Shading {
            return conicGradient(AnyGradient(gradient), center: center, angle: angle, options: options)
        }
        public static func conicGradient(
            _ gradient: AnyGradient, center: CGPoint, angle: Angle = .zero, options: GradientOptions = []
        ) -> Shading {
            return Shading { environment in
                let stops = GradientStops(gradient.provider.gradient, gradient.provider.space, environment)
                return ShapePaint(draw: { context, bounds in
                    stops.angular(context, bounds, center, angle.radians, angle.radians + 2 * .pi)
                })
            }
        }

        public static func meshGradient(_ mesh: MeshGradient) -> Shading { return style(mesh) }
    }
}
