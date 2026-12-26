// Gives a text renderer the shaped text and a place to draw it.
//
// Used by Text and custom text renderers.
// Uses Core Text to draw the lines, runs and slices supplied by the layout.
//
// Main parts, in order: the renderer protocol, its modifier, and text drawing.

import CoreGraphics
import CoreText

public protocol TextRenderer: Animatable {
    func draw(layout: Text.Layout, in ctx: inout GraphicsContext)
    func sizeThatFits(proposal: ProposedViewSize, text: TextProxy) -> CGSize
    var displayPadding: EdgeInsets { get }
}

extension TextRenderer {
    public func sizeThatFits(proposal: ProposedViewSize, text: TextProxy) -> CGSize { text.sizeThatFits(proposal) }
    public var displayPadding: EdgeInsets { EdgeInsets() }
}

struct InstalledTextRenderer {
    let measure: (ProposedViewSize, TextProxy) -> CGSize
    let draw: (Text.Layout, inout GraphicsContext) -> Void
    let padding: EdgeInsets
}

private struct TextRendererKey: EnvironmentKey {
    static let defaultValue: InstalledTextRenderer? = nil
}

extension EnvironmentValues {
    var textRenderer: InstalledTextRenderer? {
        get { self[TextRendererKey.self] }
        set { self[TextRendererKey.self] = newValue }
    }
}

@frozen
nonisolated public struct _TextRendererViewModifier<Renderer: TextRenderer>: ViewModifier {
    public typealias Body = Never
    @usableFromInline internal var renderer: Renderer

    @export(implementation) internal init(renderer: Renderer) { self.renderer = renderer }

    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        onMain {
            var changed = inputs
            let renderer = moved(modifier.value.renderer, inputs, "text renderer")
            changed.environment.textRenderer = InstalledTextRenderer(
                measure: renderer.sizeThatFits, draw: renderer.draw, padding: renderer.displayPadding)
            return body(_Graph(), changed)
        }
    }
}

extension View {
    @export(implementation)
    nonisolated public func textRenderer<Renderer: TextRenderer>(_ renderer: Renderer) -> some View {
        modifier(_TextRendererViewModifier(renderer: renderer))
    }
}

extension GraphicsContext {
    public func draw(_ line: Text.Layout.Line, options: Text.Layout.DrawingOptions = []) {
        withCGContext { context in
            context.translateBy(x: line.origin.x, y: line.origin.y)
            context.scaleBy(x: line.scale, y: -line.scale)
            context.textMatrix = .identity
            context.textPosition = .zero
            context.setShouldSubpixelQuantizeFonts(!options.contains(.disablesSubpixelQuantization))
            CTLineDraw(line.drawn.line, context)
        }
    }

    public func draw(_ run: Text.Layout.Run, options: Text.Layout.DrawingOptions = []) {
        draw(run[run.startIndex..<run.endIndex], options: options)
    }

    public func draw(_ slice: Text.Layout.RunSlice, options: Text.Layout.DrawingOptions = []) {
        guard !slice.indices.isEmpty else { return }
        withCGContext { context in
            let run = slice.run
            context.translateBy(x: run.lineOrigin.x, y: run.lineOrigin.y)
            context.scaleBy(x: run.scale, y: -run.scale)
            context.textMatrix = .identity
            context.textPosition = .zero
            context.setShouldSubpixelQuantizeFonts(!options.contains(.disablesSubpixelQuantization))
            CTRunDraw(run.glyphs, context, CFRange(location: slice.startIndex, length: slice.indices.count))
        }
    }
}
