// Draws shaped text in a view or a canvas.
//
// Used by Text and GraphicsContext.
// Uses the same layout and baseline values for measuring and painting.
//
// Main parts, in order: drawing runs, resolved text, and canvas drawing calls.

import CoreGraphics
import CoreText
import Foundation
import UIKit

extension DrawnText {
    func draw(
        in bounds: CGRect, environment: EnvironmentValues, context: CGContext, offset: CGFloat = 0,
        shading: GraphicsContext.Shading? = nil
    ) {
        context.saveGState()
        defer { context.restoreGState() }
        context.translateBy(x: bounds.left, y: bounds.bottom + offset)
        context.scaleBy(x: scale, y: -scale)
        context.textMatrix = .identity
        let rectangle = CGRect(origin: .zero, size: CGSize(width: bounds.size.width / scale,
                                                          height: bounds.size.height / scale))
        for line in lines {
            let origin = CGPoint(
                x: self.offset(line, in: bounds.size.width, environment) / scale,
                y: rectangle.size.height - line.baseline)
            for value in CTLineGetGlyphRuns(line.line) as NSArray {
                let run = value as! CTRun
                guard CTRunGetGlyphCount(run) > 0 else { continue }
                let attributes = CTRunGetAttributes(run) as NSDictionary
                var position = CGPoint.zero
                CTRunGetPositions(run, CFRange(location: 0, length: 1), &position)
                let baseline = CGPoint(x: origin.x + position.x, y: origin.y + position.y)
                if let picture = attributes[inlinePictureAttribute.rawValue] as? UIImage {
                    drawInlinePicture(picture, at: baseline, context: context)
                    continue
                }
                context.saveGState()
                context.textPosition = origin
                if let background = attributes[NSAttributedString.Key.backgroundColor.rawValue] as? UIColor {
                    var ascent: CGFloat = 0
                    var descent: CGFloat = 0
                    let width = CTRunGetTypographicBounds(run, CFRange(location: 0, length: 0), &ascent, &descent, nil)
                    context.setFillColor(background.cgColor)
                    context.fill(CGRect(baseline.x, baseline.y - descent, CGFloat(width), ascent + descent))
                }
                var target = _ShapeStyle_Shape(environment: environment)
                let foreground = attributes[textForegroundPaint.rawValue] as? AnyShapeStyleBox
                if let shading { target.paint = shading.resolve(environment) }
                else { foreground?.apply(&target) }
                if shading != nil || foreground != nil {
                    context.setTextDrawingMode(.clip)
                    CTRunDraw(run, context, CFRange(location: 0, length: 0))
                    context.setTextDrawingMode(.fill)
                    let fill = rectangle
                    target.paint.fill(Path(fill), inside: fill, style: FillStyle(), in: context)
                } else {
                    CTRunDraw(run, context, CFRange(location: 0, length: 0))
                }
                context.restoreGState()
            }
        }
    }

    private func drawInlinePicture(_ picture: UIImage, at baseline: CGPoint, context: CGContext) {
        context.saveGState()
        defer { context.restoreGState() }
        context.translateBy(x: baseline.x, y: baseline.y)
        context.scaleBy(x: 1, y: -1)
        picture.draw(in: CGRect(0, inlinePictureDescent(picture) - picture.size.height,
                                picture.size.width, picture.size.height))
    }
}

extension GraphicsContext {
    public struct ResolvedText {
        let words: NSAttributedString
        let style: TextRunStyle
        let environment: EnvironmentValues
        private var customShading: Shading?

        init(words: NSAttributedString, style: TextRunStyle, environment: EnvironmentValues) {
            (self.words, self.style, self.environment) = (words, style, environment)
        }

        public var shading: Shading {
            get { customShading ?? .foreground }
            set { customShading = newValue }
        }

        func layout(_ size: CGSize) -> DrawnText { DrawnText(words, style, environment, ProposedViewSize(size)) }

        public func measure(in size: CGSize) -> CGSize { layout(size).size }

        public func firstBaseline(in size: CGSize) -> CGFloat {
            let drawing = layout(size)
            return (drawing.lines.first?.baseline ?? 0) * drawing.scale
        }

        public func lastBaseline(in size: CGSize) -> CGFloat {
            let drawing = layout(size)
            return (drawing.lines.last?.baseline ?? 0) * drawing.scale
        }

        func paint(in rect: CGRect, context: CGContext) {
            layout(rect.size).draw(in: rect, environment: environment, context: context, shading: customShading)
        }
    }

    public func resolve(_ text: Text) -> ResolvedText {
        let settings = environment
        let style = TextRunStyle(settings)
        return ResolvedText(words: text.runs(settings, style, Date()), style: style, environment: settings)
    }

    public func draw(_ text: ResolvedText, in rect: CGRect) {
        drawFiltered { context in
            UIGraphicsPushContext(context)
            defer { UIGraphicsPopContext() }
            text.paint(in: rect, context: context)
        }
    }

    public func draw(_ text: ResolvedText, at point: CGPoint, anchor: UnitPoint = .center) {
        let size = text.measure(in: CGSize(width: CGFloat.infinity, height: CGFloat.infinity))
        draw(text, in: CGRect(point.x - anchor.x * size.width, point.y - anchor.y * size.height,
                             size.width, size.height))
    }

    public func draw(_ text: Text, in rect: CGRect) { draw(resolve(text), in: rect) }

    public func draw(_ text: Text, at point: CGPoint, anchor: UnitPoint = .center) {
        draw(resolve(text), at: point, anchor: anchor)
    }
}
