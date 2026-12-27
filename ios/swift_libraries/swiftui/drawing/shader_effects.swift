// Applies shader pictures to views, canvas filters, and shape fills.
//
// Used by the three view shader modifiers and GraphicsContext.
// Uses the same Metal pipeline for every drawing surface.
//
// Main parts, in order: reusable shader drawing, view effects, and canvas entry points.

import CoreGraphics
import CoreImage
import QuartzCore
import UIKit

private final class ShaderDrawing {
    var shader: Shader
    private let usage: Shader.UsageType
    private var hasReportedError = false

    init(_ shader: Shader, _ usage: Shader.UsageType) {
        self.shader = shader
        self.usage = usage
    }

    func draw(
        _ source: CGImage?, in bounds: CGRect, padding: CGSize = .zero, scale: CGFloat,
        environment: EnvironmentValues
    ) -> CGImage? {
        do {
            return try ShaderPipeline.made(for: shader, usage).picture(
                shader, source, bounds: bounds, padding: padding, scale: scale, environment: environment)
        } catch {
            if !hasReportedError {
                Log.log("SwiftUI shader: \(error)")
                hasReportedError = true
            }
            return nil
        }
    }
}

private final class ShaderViewSurface {
    let container = PartsView()
    let source = PartsView()
    let picture = CALayer()
    let usage: Shader.UsageType
    let drawing: ShaderDrawing

    init(_ shader: Shader, _ usage: Shader.UsageType) {
        self.usage = usage
        drawing = ShaderDrawing(shader, usage)
        container.addSubview(source)
        container.layer.addSublayer(picture)
    }

    func refresh(_ padding: CGSize, _ environment: EnvironmentValues) {
        let bounds = source.bounds
        guard bounds.size.width > 0, bounds.size.height > 0 else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        source.layer.opacity = 1
        let expanded = CGRect(-padding.width, -padding.height,
                             bounds.size.width + 2 * padding.width, bounds.size.height + 2 * padding.height)
        let format = UIGraphicsImageRendererFormat()
        format.scale = max(1, environment.displayScale)
        let original = UIGraphicsImageRenderer(size: expanded.size, format: format).image { renderer in
            renderer.cgContext.translateBy(x: padding.width, y: padding.height)
            source.layer.render(in: renderer.cgContext)
        }
        guard let shaded = drawing.draw(original.cgImage, in: bounds, padding: padding,
                                        scale: format.scale, environment: environment)
        else { picture.contents = nil; return }
        picture.frame = expanded
        picture.contentsScale = format.scale
        picture.contents = shaded
        source.layer.opacity = 0
    }
}

nonisolated public struct _ShaderFilterEffect: ViewModifier, VisualEffect, @unchecked Sendable {
    let shader: Shader
    let usage: Shader.UsageType
    let maxSampleOffset: CGSize
    let isEnabled: Bool
    public typealias Body = Never
    public typealias AnimatableData = EmptyAnimatableData

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let effect = modifier.value
        let output = body(_Graph(), inputs)
        guard effect.isEnabled else { return output }
        return onMain {
            let previous = inputs.node.kept["shader surface"] as? ShaderViewSurface
            let surface: ShaderViewSurface
            if let previous, previous.usage == effect.usage {
                surface = previous
                surface.drawing.shader = effect.shader
            } else {
                surface = ShaderViewSurface(effect.shader, effect.usage)
                inputs.node.kept["shader surface"] = surface
            }
            let padding = CGSize(
                width: max(0, effect.maxSampleOffset.width), height: max(0, effect.maxSampleOffset.height)
            )
            return output.gathering { items in
                guard !items.isEmpty else { return [] }
                return [layered(items, .center).placed { place, look, host, put in
                    host.show(surface.container, place.rectangle, look, inputs)
                    let bounds = CGRect(origin: .zero, size: place.rectangle.size)
                    surface.source.frame = bounds
                    surface.source.arrange {
                        put(Place(bounds, place.offer), Look().turned(inputs.environment.layoutDirection, in: bounds),
                            surface.source)
                    }
                    inputs.node.updates.watch(inputs.node) {
                        surface.refresh(padding, inputs.environment)
                    }
                }]
            }
        }
    }

    public static func _makeVisualEffect(
        effect: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return _makeView(modifier: effect, inputs: inputs, body: body)
    }
}

extension View {
    nonisolated public func colorEffect(_ shader: Shader, isEnabled: Bool = true) -> some View {
        return modifier(_ShaderFilterEffect(shader: shader, usage: .colorEffect,
                                            maxSampleOffset: .zero, isEnabled: isEnabled))
    }

    nonisolated public func distortionEffect(
        _ shader: Shader, maxSampleOffset: CGSize, isEnabled: Bool = true
    ) -> some View {
        return modifier(_ShaderFilterEffect(shader: shader, usage: .distortionEffect,
                                            maxSampleOffset: maxSampleOffset, isEnabled: isEnabled))
    }

    nonisolated public func layerEffect(
        _ shader: Shader, maxSampleOffset: CGSize, isEnabled: Bool = true
    ) -> some View {
        return modifier(_ShaderFilterEffect(shader: shader, usage: .layerEffect,
                                            maxSampleOffset: maxSampleOffset, isEnabled: isEnabled))
    }
}

extension VisualEffect {
    public func colorEffect(_ shader: Shader, isEnabled: Bool = true) -> some VisualEffect {
        return combining(_ShaderFilterEffect(shader: shader, usage: .colorEffect,
                                             maxSampleOffset: .zero, isEnabled: isEnabled))
    }

    public func distortionEffect(
        _ shader: Shader, maxSampleOffset: CGSize, isEnabled: Bool = true
    ) -> some VisualEffect {
        return combining(_ShaderFilterEffect(shader: shader, usage: .distortionEffect,
                                             maxSampleOffset: maxSampleOffset, isEnabled: isEnabled))
    }

    public func layerEffect(
        _ shader: Shader, maxSampleOffset: CGSize, isEnabled: Bool = true
    ) -> some VisualEffect {
        return combining(_ShaderFilterEffect(shader: shader, usage: .layerEffect,
                                             maxSampleOffset: maxSampleOffset, isEnabled: isEnabled))
    }
}

extension Shader: ShapeStyle {
    public func _apply(to shape: inout _ShapeStyle_Shape) {
        let drawing = ShaderDrawing(self, .shapeStyle)
        let environment = shape.environment
        shape.paint.draw = { context, bounds in
            guard let image = drawing.draw(nil, in: bounds, scale: max(1, environment.displayScale),
                                           environment: environment)
            else { return }
            UIGraphicsPushContext(context)
            defer { UIGraphicsPopContext() }
            UIImage(cgImage: image).draw(in: bounds)
        }
    }
}

extension GraphicsContext.Shading {
    public static func shader(_ shader: Shader, bounds: CGRect = .zero) -> Self {
        return Self { environment in
            var target = _ShapeStyle_Shape(environment: environment)
            shader._apply(to: &target)
            if bounds != .zero { target.paint.rectangle = bounds }
            return target.paint
        }
    }
}

extension GraphicsContext.Filter {
    public static func colorShader(_ shader: Shader) -> Self { return shaderFilter(shader, .colorEffect, .zero) }

    public static func distortionShader(_ shader: Shader, maxSampleOffset: CGSize) -> Self {
        return shaderFilter(shader, .distortionEffect, maxSampleOffset)
    }

    public static func layerShader(_ shader: Shader, maxSampleOffset: CGSize) -> Self {
        return shaderFilter(shader, .layerEffect, maxSampleOffset)
    }

    private static func shaderFilter(_ shader: Shader, _ usage: Shader.UsageType, _ offset: CGSize) -> Self {
        let drawing = ShaderDrawing(shader, usage)
        return Self { image, environment in
            let bounds = image.extent
            let padding = CGSize(width: max(0, offset.width), height: max(0, offset.height))
            let expanded = CGRect(bounds.left - padding.width, bounds.top - padding.height,
                                  bounds.size.width + 2 * padding.width, bounds.size.height + 2 * padding.height)
            let renderer = CIContext()
            guard let pixels = renderer.createCGImage(image, from: expanded),
                let shaded = drawing.draw(pixels, in: bounds, padding: padding, scale: 1, environment: environment)
            else { return image }
            return CIImage(cgImage: shaded).transformed(by: .init(moving: expanded.left, expanded.top))
        }
    }
}
