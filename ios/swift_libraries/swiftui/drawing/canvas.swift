// Draws paths and identified views into a canvas.
//
// Used by programs that draw their own pictures.
// Uses Core Graphics, the view layout and the canvas drawing settings.
//
// Main parts, in order: Canvas, context storage, drawing calls, and resolved pictures.

import CoreGraphics
import QuartzCore
import UIKit

nonisolated public struct Canvas<Symbols: View>: View {
    public var symbols: Symbols
    public var renderer: (inout GraphicsContext, CGSize) -> Void
    public var isOpaque: Bool
    public var colorMode: ColorRenderingMode
    public var rendersAsynchronously: Bool

    public init(
        opaque: Bool = false, colorMode: ColorRenderingMode = .nonLinear, rendersAsynchronously: Bool = false,
        renderer: @escaping (inout GraphicsContext, CGSize) -> Void, @ViewBuilder symbols: () -> Symbols
    ) {
        (self.isOpaque, self.colorMode, self.rendersAsynchronously) = (opaque, colorMode, rendersAsynchronously)
        (self.renderer, self.symbols) = (renderer, symbols())
    }

    public typealias Body = Never
    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let value = view.value
            var symbolInputs = inputs
            symbolInputs.around.isListed = true
            let parts = make(value.symbols, "canvas symbols", symbolInputs)
            let canvas = inputs.node.kept["canvas"] as? CanvasSurface ?? CanvasSurface()
            inputs.node.kept["canvas"] = canvas
            canvas.isOpaque = value.isOpaque
            canvas.contentMode = .redraw
            // At the scale being drawn for: an image renderer's may be finer than the screen's.
            canvas.contentScaleFactor = max(1, inputs.environment.displayScale)
            canvas.layer.contentsFormat = value.colorMode == .extendedLinear ? .RGBA16Float : .RGBA8Uint
            canvas.render = { context, bounds in
                var symbols: [AnyHashable: Item] = [:]
                for (index, item) in parts.items().enumerated() {
                    symbols[AnyHashable(index)] = item
                    for name in item.names { symbols[name] = item }
                }
                var drawing = GraphicsContext(context, bounds, inputs.environment, symbols: symbols)
                inputs.node.reading { value.renderer(&drawing, bounds.size) }
            }
            canvas.setNeedsDisplay()
            return _ViewOutputs { [.filling(canvas, inputs)] }
        }
    }
}

extension Canvas where Symbols == EmptyView {
    public init(
        opaque: Bool = false, colorMode: ColorRenderingMode = .nonLinear, rendersAsynchronously: Bool = false,
        renderer: @escaping (inout GraphicsContext, CGSize) -> Void
    ) {
        self.init(
            opaque: opaque, colorMode: colorMode, rendersAsynchronously: rendersAsynchronously,
            renderer: renderer
        ) { EmptyView() }
    }
}

private final class CanvasSurface: UIView {
    var render: ((CGContext, CGRect) -> Void)?

    override func draw(_ rect: CGRect) {
        if let context = UIGraphicsGetCurrentContext() { render?(context, bounds) }
    }
}

@frozen
public struct GraphicsContext {
    @usableFromInline
    final class Storage {
        let context: CGContext
        let bounds: CGRect
        let symbols: [AnyHashable: Item]
        var environment: EnvironmentValues
        var opacity = 1.0
        var blend = BlendMode.normal
        var transform = CGAffineTransform.identity
        var clips: [(CGContext) -> Void] = []
        var filters: [(Filter, FilterOptions)] = []

        init(_ context: CGContext, _ bounds: CGRect, _ environment: EnvironmentValues, _ symbols: [AnyHashable: Item]) {
            (self.context, self.bounds, self.environment, self.symbols) = (context, bounds, environment, symbols)
        }

        func copied() -> Storage {
            let copy = Storage(context, bounds, environment, symbols)
            (copy.opacity, copy.blend, copy.transform) = (opacity, blend, transform)
            (copy.clips, copy.filters) = (clips, filters)
            return copy
        }
    }

    var storage: Storage
    init(_ context: CGContext, _ bounds: CGRect, _ environment: EnvironmentValues, symbols: [AnyHashable: Item] = [:]) {
        storage = Storage(context, bounds, environment, symbols)
    }

    mutating func makeUnique() {
        if !isKnownUniquelyReferenced(&storage) { storage = storage.copied() }
    }

    public var environment: EnvironmentValues {
        get { return storage.environment }
        set { makeUnique(); storage.environment = newValue }
    }
    public var opacity: Double {
        get { return storage.opacity }
        set { makeUnique(); storage.opacity = newValue }
    }
    public var blendMode: BlendMode {
        get { return storage.blend }
        set { makeUnique(); storage.blend = newValue }
    }
    public var transform: CGAffineTransform {
        get { return storage.transform }
        set { makeUnique(); storage.transform = newValue }
    }
    public var clipBoundingRect: CGRect {
        var bounds = CGRect.zero
        withCGContext { bounds = $0.boundingBoxOfClipPath }
        return bounds
    }

    public mutating func concatenate(_ matrix: CGAffineTransform) { transform = matrix.then(transform) }
    public mutating func translateBy(x: CGFloat, y: CGFloat) { concatenate(.init(moving: x, y)) }
    public mutating func scaleBy(x: CGFloat, y: CGFloat) { concatenate(.init(stretching: x, y)) }
    public mutating func rotate(by angle: Angle) { concatenate(.init(turning: angle.radians)) }

    public mutating func clip(to path: Path, style: FillStyle = FillStyle(), options: ClipOptions = []) {
        let outline = path.applying(transform)
        let bounds = storage.bounds
        makeUnique()
        storage.clips.append { context in
            context.setShouldAntialias(style.isAntialiased)
            if options.contains(.inverse) { context.addRect(bounds) }
            context.addPath(outline.cgPath)
            context.clip(using: style.isEOFilled || options.contains(.inverse) ? .evenOdd : .winding)
        }
    }

    public mutating func clipToLayer(
        opacity: Double = 1, options: ClipOptions = [], content: (inout GraphicsContext) throws -> Void
    ) rethrows {
        let bounds = storage.bounds
        guard bounds.size.width > 0, bounds.size.height > 0 else { return }
        UIGraphicsBeginImageContextWithOptions(bounds.size, false, 0)
        defer { UIGraphicsEndImageContext() }
        guard let context = UIGraphicsGetCurrentContext() else { return }
        var layer = GraphicsContext(context, bounds, environment, symbols: storage.symbols)
        layer.transform = transform
        try content(&layer)
        if options.contains(.inverse) {
            context.setBlendMode(.destinationOut)
            context.setAlpha(CGFloat(max(0, min(1, opacity))))
            UIGraphicsGetImageFromCurrentImageContext()?.draw(in: bounds)
            context.setBlendMode(.destinationOver)
            context.setFillColor(UIColor.white.cgColor)
            context.fill(bounds)
        } else if opacity < 1 {
            context.setBlendMode(.destinationIn)
            context.setFillColor(UIColor(white: 1, alpha: CGFloat(max(0, opacity))).cgColor)
            context.fill(bounds)
        }
        guard let image = UIGraphicsGetImageFromCurrentImageContext()?.cgImage else { return }
        makeUnique()
        storage.clips.append { $0.clip(to: bounds, mask: image) }
    }

    public func withCGContext(content: (CGContext) throws -> Void) rethrows {
        let context = storage.context
        context.saveGState()
        defer { context.restoreGState() }
        for clip in storage.clips { clip(context) }
        context.concatenate(transform)
        context.setAlpha(CGFloat(min(1, max(0, opacity))))
        context.setBlendMode(blendMode.coreGraphics)
        try content(context)
    }

    public func drawLayer(content: (inout GraphicsContext) throws -> Void) rethrows {
        try withCGContext { context in
            context.beginTransparencyLayer(auxiliaryInfo: nil)
            defer { context.endTransparencyLayer() }
            var layer = GraphicsContext(context, storage.bounds, environment, symbols: storage.symbols)
            try content(&layer)
        }
    }

    public func fill(_ path: Path, with shading: Shading, style: FillStyle = FillStyle()) {
        let bounds = path.boundingRect
        var paint = shading.resolve(environment)
        if storage.filters.isEmpty { paint.opacity *= opacity }
        drawFiltered { context in
            let blend: CGBlendMode = storage.filters.isEmpty ? blendMode.coreGraphics : .normal
            paint.fill(path, inside: bounds, style: style, in: context, blend: blend)
        }
    }

    public func stroke(_ path: Path, with shading: Shading, lineWidth: CGFloat = 1) {
        stroke(path, with: shading, style: StrokeStyle(lineWidth: lineWidth))
    }

    public func stroke(_ path: Path, with shading: Shading, style: StrokeStyle) {
        fill(path.strokedPath(style), with: shading)
    }

    public func resolve(_ shading: Shading) -> Shading {
        let paint = shading.resolve(environment)
        return Shading { _ in paint }
    }

    public func resolveSymbol<ID: Hashable>(id: ID) -> ResolvedSymbol? {
        guard let item = storage.symbols[AnyHashable(id)] else { return nil }
        return onMain {
            let size = item.size(.unspecified)
            guard size.width.isFinite, size.height.isFinite, size.width > 0, size.height > 0 else { return nil }
            let bounds = CGRect(origin: .zero, size: size)
            let host = PartsView(frame: bounds)
            host.arrange {
                item.place(Place(bounds, .unspecified), Look().turned(environment.layoutDirection, in: bounds), host)
            }
            let image = UIGraphicsImageRenderer(size: size).image { context in
                host.layer.render(in: context.cgContext)
            }
            return ResolvedSymbol(image: image)
        }
    }

    public struct ResolvedSymbol {
        let image: UIImage
        public var size: CGSize { return image.size }
    }

    public struct ResolvedImage {
        let image: UIImage
        public let baseline: CGFloat
        public var shading: Shading?
        public var size: CGSize { return image.size }
    }

    public func draw(_ symbol: ResolvedSymbol, at point: CGPoint, anchor: UnitPoint = .center) {
        draw(symbol, in: imageRectangle(at: point, size: symbol.size, anchor: anchor))
    }
    public func draw(_ symbol: ResolvedSymbol, in rect: CGRect) {
        drawImage(symbol.image, rect)
    }
    public func resolve(_ image: Image) -> ResolvedImage {
        let picture = onMain { image.resolved(environment) } ?? UIImage()
        return ResolvedImage(image: picture, baseline: picture.size.height - inlinePictureDescent(picture))
    }

    public func draw(_ image: Image, at point: CGPoint, anchor: UnitPoint = .center) {
        draw(resolve(image), at: point, anchor: anchor)
    }

    public func draw(_ image: Image, in rect: CGRect, style: FillStyle = FillStyle()) {
        draw(resolve(image), in: rect, style: style)
    }

    public func draw(_ image: ResolvedImage, at point: CGPoint, anchor: UnitPoint = .center) {
        draw(image, in: imageRectangle(at: point, size: image.size, anchor: anchor))
    }
    public func draw(_ image: ResolvedImage, in rect: CGRect, style: FillStyle = FillStyle()) {
        if let shading = image.shading, let mask = image.image.cgImage {
            withCGContext { context in
                context.clip(to: rect, mask: mask)
                shading.resolve(environment).fill(Path(rect), inside: rect, style: style, in: context)
            }
        } else {
            drawImage(image.image, rect)
        }
    }

    func drawImage(_ image: UIImage, _ rect: CGRect) {
        drawFiltered { context in
            UIGraphicsPushContext(context)
            defer { UIGraphicsPopContext() }
            image.draw(in: rect)
        }
    }
}

private func imageRectangle(at point: CGPoint, size: CGSize, anchor: UnitPoint) -> CGRect {
    return CGRect(point.x - size.width * anchor.x, point.y - size.height * anchor.y, size.width, size.height)
}
