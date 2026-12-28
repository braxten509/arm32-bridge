// Lays out and draws the same shaped lines so their sizes and baselines agree.
//
// Used by Text and views that put text inside their own layout.
// Uses Core Text for line breaks and UIKit for the drawing surface.
//
// Main parts, in order: line measurement, fitting, drawing, and the Text view.

import CoreGraphics
@_spi(GameBridge) import CoreText
import Foundation
import UIKit

let textParagraphAdvance = NSAttributedString.Key("SwiftUIParagraphAdvance")
let textParagraphLeading = NSAttributedString.Key("SwiftUIParagraphLeading")
let textParagraphAlignment = NSAttributedString.Key("SwiftUIParagraphAlignment")
let textParagraphHeight = NSAttributedString.Key("SwiftUIParagraphHeight")
let textForegroundPaint = NSAttributedString.Key("SwiftUIForegroundPaint")

struct DrawnTextLine {
    let line: CTLine
    let width: CGFloat
    let ascent: CGFloat
    let descent: CGFloat
    let leading: CGFloat
    let alignment: CTTextAlignment?
    var baseline: CGFloat = 0

    init(_ line: CTLine, fallback: [NSAttributedString.Key: Any]) {
        self.line = line
        var ascent: CGFloat = 0
        var descent: CGFloat = 0
        var leading: CGFloat = 0
        let advance = CTLineGetTypographicBounds(line, &ascent, &descent, &leading)
        width = max(CGFloat(advance - CTLineGetTrailingWhitespaceWidth(line)), 0)
        var paragraphHeight: CGFloat = 0
        var heightRule = fallback[textParagraphHeight] as? AttributedString.LineHeight
        var baselineExpansion: CGFloat = 0
        var adjustment: CGFloat = 0
        var alignment: CTTextAlignment?
        let runs = CTLineGetGlyphRuns(line) as NSArray
        if runs.count == 0, let font = fallback[.font] as? UIFont {
            ascent = font.ascender
            descent = -font.descender
            paragraphHeight = fallback[textParagraphAdvance] as? CGFloat ?? 0
            adjustment = fallback[textParagraphLeading] as? CGFloat ?? 0
        }
        for value in runs {
            let run = value as! CTRun
            let attributes = CTRunGetAttributes(run) as NSDictionary
            if let height = attributes[textParagraphAdvance.rawValue] as? CGFloat {
                paragraphHeight = max(paragraphHeight, height)
            }
            if let custom = attributes[textParagraphHeight.rawValue] as? AttributedString.LineHeight {
                heightRule = custom
            }
            if let extra = attributes[textParagraphLeading.rawValue] as? CGFloat { adjustment = extra }
            if alignment == nil { alignment = attributes[textParagraphAlignment.rawValue] as? CTTextAlignment }
            if let shift = attributes[NSAttributedString.Key.baselineOffset.rawValue] as? CGFloat, shift != 0 {
                var runAscent: CGFloat = 0
                var runDescent: CGFloat = 0
                _ = CTRunGetTypographicBounds(run, CFRange(location: 0, length: 0), &runAscent, &runDescent, nil)
                ascent = max(ascent, runAscent + shift)
                descent = max(descent, runDescent - shift)
                baselineExpansion = max(baselineExpansion, abs(shift))
            }
        }
        self.ascent = ascent
        self.descent = descent
        self.alignment = alignment
        let lineHeight = ascent + descent
        if let heightRule {
            switch heightRule.rule {
            case .variable: paragraphHeight = lineHeight
            case let .multiple(factor): paragraphHeight = lineHeight * factor
            case let .leading(increase): paragraphHeight = lineHeight + increase
            case let .exact(points): paragraphHeight = points
            }
        }
        self.leading = (paragraphHeight > 0 ? paragraphHeight + baselineExpansion - lineHeight : 0) + adjustment
    }

    var height: CGFloat { max(ascent + descent, 0) }
    var advance: CGFloat { max(height + leading, 0) }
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
        let fallback = style.attributes(environment)
        let typesetter = CTTypesetterCreateWithAttributedString(attributed as CFAttributedString)
        let string = attributed.string as NSString
        let limit = max(environment.lineLimit ?? Int.max, 1)
        let hasEmptyLine = attributed.length == 0 || attributed.string.last?.isNewline == true
        let emptyLine = CTLineCreateWithAttributedString(NSAttributedString(string: "") as CFAttributedString)

        func shaped(_ position: Int, _ count: Int) -> CTLine {
            count == 0 ? emptyLine : CTTypesetterCreateLine(typesetter, CFRange(location: position, length: count))
        }

        func fit(at scale: CGFloat) -> (lines: [DrawnTextLine], truncated: Bool) {
            let available = width.map { $0 / scale }
            var position = 0
            var finalEmptyLine = hasEmptyLine
            var lines: [DrawnTextLine] = []
            var truncated = false

            while position < attributed.length || finalEmptyLine {
                let remaining = attributed.length - position
                let paragraphEnd = remaining > 0 ? NSMaxRange(string.lineRange(
                    for: NSRange(location: position, length: 0))) : position
                let availableCount = paragraphEnd - position
                let suggested = available.map {
                    CTTypesetterSuggestLineBreak(typesetter, position, Double($0))
                } ?? availableCount
                var count = min(suggested, availableCount)
                if count == 0 && availableCount > 0 {
                    count = string.rangeOfComposedCharacterSequence(at: position).length
                }
                let empty = count == 0
                let next = position + count
                let more = next < attributed.length || (finalEmptyLine && !empty)
                let original = shaped(position, count)
                var line = DrawnTextLine(original, fallback: fallback)
                let previous = lines.last
                func baseline(for line: DrawnTextLine) -> CGFloat {
                    guard let previous else { return line.ascent }
                    let gap = previous.advance - previous.ascent
                    return previous.baseline + gap + line.ascent + environment.lineSpacing
                }
                let naturalBaseline = baseline(for: line)
                let lastByHeight: Bool
                if more, let height {
                    let nextHeight = (naturalBaseline + line.advance + line.descent) * scale
                    lastByHeight = nextHeight > height
                } else {
                    lastByHeight = false
                }

                if let available, line.width > available || (more && (lines.count + 1 == limit || lastByHeight)) {
                    let attributes = remaining > 0
                        ? attributed.attributes(at: position, effectiveRange: nil) : fallback
                    let token = NSAttributedString(string: "…", attributes: attributes)
                    let tokenLine = CTLineCreateWithAttributedString(token as CFAttributedString)
                    let mode: CTLineTruncationType
                    switch environment.truncationMode {
                    case .head: mode = .start
                    case .middle: mode = .middle
                    case .tail: mode = .end
                    }
                    let full = shaped(position, availableCount)
                    let fitWidth = Double(available)
                    let fitted = CTLineCreateTruncatedLine(full, fitWidth, mode, tokenLine)
                    if let fitted {
                        if more && CTLineGetTypographicBounds(full, nil, nil, nil) <= fitWidth {
                            let prefix = NSMutableAttributedString(attributedString: attributed.attributedSubstring(
                                from: NSRange(location: position, length: availableCount)))
                            while prefix.string.last?.isWhitespace == true {
                                let chars = prefix.string as NSString
                                prefix.deleteCharacters(
                                    in: chars.rangeOfComposedCharacterSequence(at: chars.length - 1)
                                )
                            }
                            prefix.append(token)
                            let withToken = CTLineCreateWithAttributedString(prefix as CFAttributedString)
                            let shortened = CTLineCreateTruncatedLine(withToken, fitWidth, mode, tokenLine)
                            line = DrawnTextLine(shortened ?? withToken, fallback: fallback)
                        } else {
                            line = DrawnTextLine(fitted, fallback: fallback)
                        }
                    } else {
                        line = DrawnTextLine(tokenLine, fallback: fallback)
                    }
                    truncated = true
                }
                line.baseline = baseline(for: line)
                lines.append(line)
                position = next
                if empty { finalEmptyLine = false }
                if lines.count >= limit || lastByHeight {
                    truncated = truncated || more
                    break
                }
            }
            return (lines, truncated)
        }

        let minimum = max(0.01, min(environment.minimumScaleFactor, 1))
        var scale: CGFloat = 1
        var result = fit(at: scale)
        if result.truncated && minimum < 1 {
            scale = minimum
            result = fit(at: scale)
            var upper: CGFloat = 1
            for _ in 0..<12 where !result.truncated {
                let middle = (scale + upper) / 2
                let candidate = fit(at: middle)
                if candidate.truncated { upper = middle }
                else { (scale, result) = (middle, candidate) }
            }
        }

        let reserved = max(environment.textSettings.minimumLines - result.lines.count, 0)
        let last = result.lines.last
        let measuredHeight = (last?.baseline ?? 0) + (last?.descent ?? 0)
            + CGFloat(reserved) * ((last?.advance ?? 0) + environment.lineSpacing)
        let measuredWidth = (result.lines.map(\.width).max() ?? 0) * scale
        let pixels = max(environment.displayScale, 1)
        func roundUp(_ value: CGFloat) -> CGFloat { (value * pixels).rounded(.up) / pixels }
        size = CGSize(width: min(roundUp(measuredWidth), width ?? .infinity), height: roundUp(measuredHeight * scale))
        lines = result.lines
        truncated = result.truncated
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
        switch line.alignment {
        case .left?: return 0
        case .right?: return extra
        case .center?: return extra / 2
        default: break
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
        text.draw(in: bounds, environment: environment, context: context, offset: offset)
    }
}

private struct TextMarkerKey: EnvironmentKey {
    static var defaultValue: ((NSAttributedString) -> NSAttributedString)? { return nil }
}

extension EnvironmentValues {
    /// What a kit beside SwiftUI does to the words of every text below, for instance marking links.
    @_spi(Kits) public var kitTextMarker: ((NSAttributedString) -> NSAttributedString)? {
        get { return self[TextMarkerKey.self] }
        set { self[TextMarkerKey.self] = newValue }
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
            let marker = environment.kitTextMarker
            func shown(_ words: NSAttributedString) -> NSAttributedString {
                if let marker { return marker(words) }
                return words
            }
            let attributed = shown(text.runs(environment, style, now))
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
            // Marked links are tapped in the same text view that selection uses.
            var hasMarkedLink = false
            if marker != nil {
                let whole = NSRange(location: 0, length: attributed.length)
                attributed.enumerateAttribute(.link, in: whole) { link, _, _ in
                    if link != nil { hasMarkedLink = true }
                }
            }
            if (environment.allowsTextSelection || hasMarkedLink) && environment.redactionReasons.isEmpty {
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
                    case .interpolate, .symbol: surface.slide = 2
                    default: break
                    }
                }
            }
            if case let .number(number) = transition { node.kept["transition number"] = number }
            surface.words = attributed
            surface.progress = CGFloat(max(0, min(surface.movement.value(at: node.updates.now), 1)))
            if surface.movement.isMoving { node.updates.keepMoving(node) } else { surface.previous = nil }

            func words(for offer: ProposedViewSize) -> NSAttributedString {
                guard environment.textUsesWidthVariant, let width = offer.width, width.isFinite else {
                    return attributed
                }
                var settings = environment
                settings.textVariantWidth = Int(max(0, min(width, CGFloat(Int32.max))))
                return shown(text.runs(settings, style, now))
            }
            func layout(_ offer: ProposedViewSize) -> DrawnText {
                DrawnText(words(for: offer), style, environment, offer)
            }

            let spot = node.kept["text layout spot"] as? Spot ?? Spot(inputs.around.spaces)
            node.kept["text layout spot"] = spot
            var reportedLayout: Text.Layout?
            let proxy = TextProxy(measure: { layout($0).size })
            var item = Item(size: { offer in
                environment.textRenderer?.measure(offer, proxy) ?? layout(offer).size
            }) { place, look, host in
                let drawn = layout(place.offer)
                surface.text = drawn
                if environment.textUsesWidthVariant {
                    let localized = words(for: place.offer)
                    surface.accessibilityLabel = localized.string
                    if let selectable, selectable.attributedText != localized { selectable.attributedText = localized }
                }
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
                let pixels = max(environment.displayScale, 1)
                return line.map { ($0.baseline * drawn.scale * pixels).rounded(.up) / pixels }
            }
            item.spacing = ViewSpacing(gap: 8)
            item.traits[ObjectIdentifier(ControlTitleTrait.self)] = Kept(value: surface.accessibilityLabel)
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
