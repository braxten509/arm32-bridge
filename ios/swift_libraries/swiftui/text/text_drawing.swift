// Lays out and draws the same shaped lines so their sizes and baselines agree.
//
// Used by Text and views that put text inside their own layout.
// Uses Core Text for line breaks and UIKit for the drawing surface.
//
// Main parts, in order: line measurement, fitting, drawing, and the Text view.

import CoreGraphics
import CoreText
import Foundation
import UIKit

struct DrawnTextLine {
    let line: CTLine
    let width: CGFloat
    let ascent: CGFloat
    let descent: CGFloat
    let leading: CGFloat
    var baseline: CGFloat = 0

    init(_ line: CTLine, _ fallback: UIFont, leading adjustment: CGFloat) {
        self.line = line
        var ascent: CGFloat = 0
        var descent: CGFloat = 0
        var leading: CGFloat = 0
        let advance = CTLineGetTypographicBounds(line, &ascent, &descent, &leading)
        width = max(CGFloat(advance - CTLineGetTrailingWhitespaceWidth(line)), 0)
        self.ascent = max(ascent, fallback.ascender)
        self.descent = max(descent, -fallback.descender)
        self.leading = max(leading, fallback.leading) + adjustment
    }

    var height: CGFloat { max(ascent + descent + leading, 0) }
}

struct DrawnText {
    let lines: [DrawnTextLine]
    let size: CGSize
    let truncated: Bool
    let scale: CGFloat

    init(
        _ attributed: NSAttributedString, _ style: TextRunStyle, _ environment: EnvironmentValues,
        _ offer: ProposedViewSize
    ) {
        let width = offer.width.flatMap { $0.isFinite ? max($0, 0) : nil }
        let height = offer.height.flatMap { $0.isFinite ? max($0, 0) : nil }
        let uiFont = style.attributes(environment)[.font] as? UIFont ?? UIFont.systemFont(ofSize: 17)
        let adjustment: CGFloat
        switch style.font.provider.choice.leading {
        case .standard: adjustment = 0
        case .tight: adjustment = -uiFont.pointSize * 0.1
        case .loose: adjustment = uiFont.pointSize * 0.1
        }

        func makeLine(_ line: CTLine) -> DrawnTextLine {
            DrawnTextLine(line, uiFont, leading: adjustment)
        }

        let typesetter = CTTypesetterCreateWithAttributedString(attributed as CFAttributedString)
        let string = attributed.string as NSString
        let limit = max(environment.lineLimit ?? Int.max, 1)
        var position = 0
        var finalEmptyLine = attributed.length == 0 || attributed.string.last?.isNewline == true
        var lines: [DrawnTextLine] = []
        var usedHeight: CGFloat = 0
        var scale: CGFloat = 1
        var truncated = false

        while position < attributed.length || finalEmptyLine {
            let paragraph =
                position < attributed.length
                ? string.lineRange(for: NSRange(location: position, length: 0))
                : NSRange(location: position, length: 0)
            let remaining = NSMaxRange(paragraph) - position
            let available = Double(width ?? 1_000_000)
            let suggested = width == nil ? remaining : CTTypesetterSuggestLineBreak(typesetter, position, available)
            var count = min(suggested, remaining)
            if count == 0 && remaining > 0 { count = string.rangeOfComposedCharacterSequence(at: position).length }
            let empty = count == 0
            let original = CTTypesetterCreateLine(typesetter, CFRange(location: position, length: count))
            var line = makeLine(original)
            let lineSpacing = lines.isEmpty ? 0 : environment.lineSpacing
            if !lines.isEmpty, let height, usedHeight + lineSpacing + line.height > height {
                truncated = true
                break
            }

            if lines.count + 1 == limit {
                let more = position + count < attributed.length || (finalEmptyLine && !empty)
                if more || line.width > (width ?? .infinity) {
                    let source = attributed.attributedSubstring(from: NSRange(location: position, length: remaining))
                    let fullLine = CTLineCreateWithAttributedString(source as CFAttributedString)
                    let full = makeLine(fullLine)
                    let ratio = (width ?? full.width) / max(full.width, 1)
                    let minimum = max(0, min(environment.minimumScaleFactor, 1))
                    if limit == 1 && remaining == attributed.length && ratio >= minimum && minimum < 1 && ratio < 1 {
                        line = full
                        scale = ratio
                    } else if let width {
                        let end = max(0, min(position, attributed.length - 1))
                        let attributes =
                            attributed.length == 0
                            ? style.attributes(environment) : attributed.attributes(at: end, effectiveRange: nil)
                        let token = NSAttributedString(string: "…", attributes: attributes)
                        let tokenLine = CTLineCreateWithAttributedString(token as CFAttributedString)
                        let mode: CTLineTruncationType
                        switch environment.truncationMode {
                        case .head: mode = .start
                        case .middle: mode = .middle
                        case .tail: mode = .end
                        }
                        let fitted = CTLineCreateTruncatedLine(fullLine, Double(width), mode, tokenLine)
                        line = makeLine(fitted ?? tokenLine)
                        truncated = true
                    }
                }
            }

            usedHeight += lineSpacing
            line.baseline = usedHeight + line.ascent
            lines.append(line)
            usedHeight += line.height
            position += count
            if empty { finalEmptyLine = false }
            if lines.count >= limit { break }
        }

        let minimumLines = max(environment.textSettings.minimumLines, lines.count)
        let reserved = CGFloat(minimumLines - lines.count) * (uiFont.lineHeight + environment.lineSpacing)
        let measuredWidth = (lines.map(\.width).max() ?? 0) * scale
        let pixels = max(environment.displayScale, 1)
        func roundUp(_ value: CGFloat) -> CGFloat { (value * pixels).rounded(.up) / pixels }
        self.size = CGSize(
            width: min(roundUp(measuredWidth), width ?? .infinity),
            height: roundUp((usedHeight + reserved) * scale))
        self.lines = lines
        self.truncated = truncated
        self.scale = scale
    }

    func offset(_ line: DrawnTextLine, in width: CGFloat, _ environment: EnvironmentValues) -> CGFloat {
        let extra = max(width - line.width * scale, 0)
        let rightToLeft: Bool
        if environment.textAlignmentStrategy.usesWritingDirection,
            let run = (CTLineGetGlyphRuns(line.line) as NSArray).firstObject
        {
            rightToLeft = CTRunGetStatus(run as! CTRun).contains(.rightToLeft)
        } else {
            rightToLeft = environment.layoutDirection == .rightToLeft
        }
        switch environment.multilineTextAlignment {
        case .leading: return rightToLeft ? extra : 0
        case .center: return extra / 2
        case .trailing: return rightToLeft ? 0 : extra
        }
    }
}

private final class DrawnTextView: UIView {
    var text: DrawnText?
    var previous: DrawnText?
    var words: NSAttributedString?
    var movement = Movement<Double>(1)
    var progress: CGFloat = 1
    var slide: CGFloat = 0
    var environment = EnvironmentValues()

    override func draw(_ rect: CGRect) {
        guard let text, let context = UIGraphicsGetCurrentContext() else { return }
        context.saveGState()
        defer { context.restoreGState() }
        if environment.redactionReasons.contains(.placeholder)
            || (environment.redactionReasons.contains(.privacy) && environment.textSettings.privateContent)
        {
            UIColor.label.withAlphaComponent(0.2).setFill()
            for line in text.lines where line.width > 0 {
                let width = line.width * text.scale
                let height = (line.ascent + line.descent) * text.scale * 0.65
                let left = text.offset(line, in: bounds.size.width, environment)
                let top = line.baseline * text.scale - height * 0.8
                UIBezierPath(roundedRect: CGRect(left, top, width, height), cornerRadius: 3).fill()
            }
            return
        }
        if let previous {
            draw(previous, in: context, opacity: 1 - progress, offset: -slide * progress)
        }
        draw(text, in: context, opacity: progress, offset: slide * (1 - progress))
    }

    private func draw(_ text: DrawnText, in context: CGContext, opacity: CGFloat, offset: CGFloat) {
        context.saveGState()
        defer { context.restoreGState() }
        context.setAlpha(opacity)
        if let renderer = environment.textRenderer {
            context.translateBy(x: 0, y: offset)
            var graphics = GraphicsContext(context, bounds, environment)
            graphics.opacity = Double(opacity)
            renderer.draw(Text.Layout(text, environment, width: bounds.size.width), &graphics)
            return
        }
        context.translateBy(x: 0, y: bounds.size.height - offset)
        context.scaleBy(x: text.scale, y: text.scale)
        context.textMatrix = .identity
        for line in text.lines {
            let left = text.offset(line, in: bounds.size.width, environment)
            let origin = CGPoint(x: left / text.scale, y: bounds.size.height / text.scale - line.baseline)
            context.textPosition = origin
            CTLineDraw(line.line, context)
            for value in CTLineGetGlyphRuns(line.line) as NSArray {
                let run = value as! CTRun
                let attributes = CTRunGetAttributes(run) as NSDictionary
                guard let picture = attributes[inlinePictureAttribute.rawValue] as? UIImage else { continue }
                var position = CGPoint.zero
                CTRunGetPositions(run, CFRange(location: 0, length: 1), &position)
                context.saveGState()
                context.translateBy(x: origin.x + position.x, y: origin.y + position.y)
                context.scaleBy(x: 1, y: -1)
                picture.draw(
                    in: CGRect(
                        x: 0, y: -picture.size.height, width: picture.size.width,
                        height: picture.size.height))
                context.restoreGState()
            }
        }
    }
}

extension Text: View {
    public typealias Body = Never

    nonisolated public static func _makeView(view: _GraphValue<Text>, inputs: _ViewInputs) -> _ViewOutputs {
        onMain {
            let text = view.value
            let environment = inputs.environment
            let now = Date()
            let style = TextRunStyle(environment)
            let attributed = text.runs(environment, style, now)
            let node = inputs.node
            let surface = node.kept["text surface"] as? DrawnTextView ?? DrawnTextView()
            node.kept["text surface"] = surface
            surface.isOpaque = false
            surface.contentMode = .redraw
            surface.isUserInteractionEnabled = false
            surface.isAccessibilityElement = true
            surface.accessibilityLabel = attributed.string
            surface.accessibilityTraits = .staticText
            var speech: [NSAttributedString.Key: Any] = [:]
            for modifier in text.modifiers {
                guard case let .anyTextModifier(box) = modifier else { continue }
                switch box.change {
                case let .accessibility(label): surface.accessibilityLabel = label._resolveText(in: environment)
                case let .heading(level):
                    if level == .unspecified {
                        surface.accessibilityTraits.remove(.header)
                    } else {
                        surface.accessibilityTraits.insert(.header)
                    }
                case let .accessibilityType(type):
                    speech[NSAttributedString.Key("UIAccessibilityTextContentType")] = type.name
                case let .speech(key, value): speech[NSAttributedString.Key(key)] = value.base
                default: break
                }
            }
            if !speech.isEmpty, let label = surface.accessibilityLabel {
                surface.accessibilityAttributedLabel = NSAttributedString(string: label, attributes: speech)
            }
            surface.environment = environment
            let selectable: UITextView?
            if environment.allowsTextSelection && environment.redactionReasons.isEmpty {
                let view = node.kept["selectable text"] as? UITextView ?? UITextView()
                node.kept["selectable text"] = view
                view.isEditable = false
                view.isSelectable = true
                view.isScrollEnabled = false
                view.textContainerInset = .zero
                view.textContainer.lineFragmentPadding = 0
                view.textContainer.maximumNumberOfLines = environment.lineLimit ?? 0
                view.backgroundColor = .clear
                if view.attributedText != attributed { view.attributedText = attributed }
                selectable = view
            } else {
                selectable = nil
            }
            if text.changesWithTime { node.updates.keepMoving(node) }

            let transition = environment.contentTransition.kind
            if let previous = surface.words, !previous.isEqual(to: attributed) {
                surface.movement.finish()
                surface.previous = nil
                surface.slide = 0
                if transition != .identity, inputs.transaction.animation != nil {
                    surface.previous = surface.text
                    surface.movement = Movement(0)
                    surface.movement.go(to: 1, inputs.transaction, environment, at: node.updates.now)
                    switch transition {
                    case let .numeric(down): surface.slide = down ? -8 : 8
                    case let .number(number):
                        let oldNumber = node.kept["transition number"] as? Double ?? number
                        surface.slide = number < oldNumber ? -8 : 8
                    case .interpolate: surface.slide = 2
                    default: break
                    }
                }
            }
            if case let .number(number) = transition { node.kept["transition number"] = number }
            surface.words = attributed
            surface.progress = CGFloat(max(0, min(surface.movement.value(at: node.updates.now), 1)))
            if surface.movement.isMoving { node.updates.keepMoving(node) } else { surface.previous = nil }

            func layout(_ offer: ProposedViewSize) -> DrawnText { DrawnText(attributed, style, environment, offer) }

            let spot = node.kept["text layout spot"] as? Spot ?? Spot(inputs.around.spaces)
            node.kept["text layout spot"] = spot
            var reportedLayout: Text.Layout?
            let proxy = TextProxy(measure: { layout($0).size })
            var item = Item(size: { offer in
                environment.textRenderer?.measure(offer, proxy) ?? layout(offer).size
            }) { place, look, host in
                let drawn = layout(place.offer)
                surface.text = drawn
                spot.note(place.rectangle, look, host)
                reportedLayout = Text.Layout(drawn, environment, width: place.rectangle.size.width)
                surface.setNeedsDisplay()
                if let selectable {
                    host.show(selectable, place.rectangle, look, inputs)
                    return
                }
                if let padding = environment.textRenderer?.padding {
                    let rectangle = place.rectangle
                    surface.bounds = CGRect(
                        x: -padding.leading, y: -padding.top, width: rectangle.size.width + padding.width,
                        height: rectangle.size.height + padding.height)
                    host.show(
                        surface,
                        CGRect(
                            rectangle.left - padding.leading, rectangle.top - padding.top,
                            rectangle.size.width + padding.width, rectangle.size.height + padding.height), look, inputs)
                } else {
                    surface.bounds = CGRect(origin: .zero, size: surface.bounds.size)
                    host.show(surface, place.rectangle, look, inputs)
                }
            }
            item.guide = { key, size in
                guard
                    key == VerticalAlignment.firstTextBaseline.key
                        || key == VerticalAlignment.lastTextBaseline.key
                else { return nil }
                let drawn = layout(ProposedViewSize(size))
                let line = key == VerticalAlignment.firstTextBaseline.key ? drawn.lines.first : drawn.lines.last
                return line.map { $0.baseline * drawn.scale }
            }
            item.spacing = ViewSpacing(gap: 8)
            let made = item
            return _ViewOutputs(
                items: { [made] },
                preferences: { key in
                    guard key == ObjectIdentifier(Text.LayoutKey.self), let reportedLayout else { return [] }
                    let value = Text.LayoutKey.AnchoredLayout(
                        origin: Anchor<CGPoint>.Source.topLeading.anchor(spot),
                        layout: reportedLayout)
                    return [Kept(value: [value])]
                })
        }
    }
    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? { 1 }
}
