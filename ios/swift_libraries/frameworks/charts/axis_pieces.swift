// What an axis mark is drawn with: grid lines, ticks, labels, and the looks changed on them.
//
// Used inside AxisMarks by programs; read by the layout.
// Uses the protocols of axis_protocols.swift.
//
// Main parts, in order: the pieces the layout reads, AxisGridLine, AxisTick, AxisValueLabel and its
// settings, the modifiers of axis marks and of axis content.

import Foundation
import SwiftUI

/// Looks a program changed on an axis mark.
struct AxisLook {
    var style: AnyShapeStyle?
    var font: Font?
    var offset = CGSize.zero
}

struct AxisLineSpec {
    var centered: Bool?
    var stroke: StrokeStyle?
    var length: AxisTick.Length = .automatic
    /// Whether the line lies on whole pixels; nil is the usual, which does.
    var snapsToPixel: Bool?
    /// How far the line is moved across itself.
    var pixelOffset: CGFloat = 0
    var look = AxisLook()
}

struct AxisLabelSpec {
    var centered: Bool?
    var anchor: UnitPoint?
    var alignment: Alignment?
    var collision: AxisValueLabelCollisionResolution = .automatic
    var offsetsMarks: Bool?
    var orientation: AxisValueLabelOrientation = .automatic
    var horizontalSpacing: CGFloat?
    var verticalSpacing: CGFloat?
    var content: (() -> AnyView)?
    var format: ((PlotValue) -> String?)?
    var look = AxisLook()
}

enum AxisPiece {
    case gridLine(AxisLineSpec)
    case tick(AxisLineSpec)
    case label(AxisLabelSpec)

    var look: AxisLook {
        get {
            switch self {
            case .gridLine(let line), .tick(let line): return line.look
            case .label(let label): return label.look
            }
        }
        set {
            switch self {
            case .gridLine(var line):
                line.look = newValue
                self = .gridLine(line)
            case .tick(var line):
                line.look = newValue
                self = .tick(line)
            case .label(var label):
                label.look = newValue
                self = .label(label)
            }
        }
    }
}

/// A line across the plot at a value of the axis.
public struct AxisGridLine: AxisMark {
    var spec: AxisLineSpec

    public init(centered: Bool? = nil, stroke: StrokeStyle? = nil) {
        spec = AxisLineSpec(centered: centered, stroke: stroke)
    }

    public init(centered: Bool?, stroke: StrokeStyle?, snapToPixel: Bool?, pixelOffset: CGFloat?) {
        self.init(centered: centered, stroke: stroke)
        (spec.snapsToPixel, spec.pixelOffset) = (snapToPixel, pixelOffset ?? 0)
    }
}

extension AxisGridLine: AxisMarkDescribing {
    func pieces() -> [AxisPiece] { [.gridLine(spec)] }
}

/// A short line beside the plot at a value of the axis.
public struct AxisTick: AxisMark {
    /// How long a tick is.
    public struct Length: CustomStringConvertible {
        enum Form {
            case automatic
            case label(CGFloat)
            case longestLabel(CGFloat)
            case points(CGFloat)
        }
        var form: Form

        public static var automatic: Length { Length(form: .automatic) }
        public static var label: Length { Length(form: .label(0)) }
        public static func label(extendPastBy: CGFloat = 0) -> Length { Length(form: .label(extendPastBy)) }
        public static var longestLabel: Length { Length(form: .longestLabel(0)) }
        public static func longestLabel(extendPastBy: CGFloat = 0) -> Length {
            Length(form: .longestLabel(extendPastBy))
        }
        public var description: String { "\(form)" }
    }

    var spec: AxisLineSpec

    public init(centered: Bool? = nil, length: Length = .automatic, stroke: StrokeStyle? = nil) {
        spec = AxisLineSpec(centered: centered, stroke: stroke, length: length)
    }

    public init(centered: Bool? = nil, length: CGFloat, stroke: StrokeStyle? = nil) {
        spec = AxisLineSpec(centered: centered, stroke: stroke, length: Length(form: .points(length)))
    }

    public init(
        centered: Bool?, length: Length, stroke: StrokeStyle?, snapToPixel: Bool?, pixelOffset: CGFloat?
    ) {
        self.init(centered: centered, length: length, stroke: stroke)
        (spec.snapsToPixel, spec.pixelOffset) = (snapToPixel, pixelOffset ?? 0)
    }

    public init(
        centered: Bool?, length: CGFloat, stroke: StrokeStyle?, snapToPixel: Bool?, pixelOffset: CGFloat?
    ) {
        self.init(centered: centered, length: length, stroke: stroke)
        (spec.snapsToPixel, spec.pixelOffset) = (snapToPixel, pixelOffset ?? 0)
    }
}

extension AxisTick: AxisMarkDescribing {
    func pieces() -> [AxisPiece] { [.tick(spec)] }
}

/// Which way an axis label reads.
public struct AxisValueLabelOrientation: CustomStringConvertible {
    enum Form: String { case automatic, horizontal, vertical, verticalReversed }
    var form: Form

    public static var automatic: AxisValueLabelOrientation { .init(form: .automatic) }
    public static var horizontal: AxisValueLabelOrientation { .init(form: .horizontal) }
    public static var vertical: AxisValueLabelOrientation { .init(form: .vertical) }
    public static var verticalReversed: AxisValueLabelOrientation { .init(form: .verticalReversed) }
    public var description: String { form.rawValue }
}

/// What happens to axis labels that would run into each other.
public struct AxisValueLabelCollisionResolution: CustomStringConvertible {
    enum Form {
        case automatic
        case greedy(priority: Double, spacing: CGFloat?)
        case truncate
        case disabled
    }
    var form: Form

    public static var automatic: AxisValueLabelCollisionResolution { .init(form: .automatic) }
    public static var greedy: AxisValueLabelCollisionResolution { .init(form: .greedy(priority: 0, spacing: nil)) }
    public static func greedy(
        priority: Double = 0, minimumSpacing: CGFloat? = nil
    ) -> AxisValueLabelCollisionResolution {
        .init(form: .greedy(priority: priority, spacing: minimumSpacing))
    }
    public static var truncate: AxisValueLabelCollisionResolution { .init(form: .truncate) }
    public static var disabled: AxisValueLabelCollisionResolution { .init(form: .disabled) }
    public var description: String { "\(form)" }
}

/// The label of a value of the axis.
public struct AxisValueLabel<Content: View>: AxisMark {
    var spec: AxisLabelSpec

    public init(
        centered: Bool? = nil, anchor: UnitPoint? = nil, multiLabelAlignment: Alignment? = nil,
        collisionResolution: AxisValueLabelCollisionResolution = .automatic, offsetsMarks: Bool? = nil,
        orientation: AxisValueLabelOrientation = .automatic, horizontalSpacing: CGFloat? = nil,
        verticalSpacing: CGFloat? = nil, @ViewBuilder content: () -> Content
    ) {
        let made = content()
        spec = AxisLabelSpec(
            centered: centered, anchor: anchor, alignment: multiLabelAlignment, collision: collisionResolution,
            offsetsMarks: offsetsMarks, orientation: orientation, horizontalSpacing: horizontalSpacing,
            verticalSpacing: verticalSpacing, content: { AnyView(made) })
    }
}

extension AxisValueLabel: AxisMarkDescribing {
    func pieces() -> [AxisPiece] { [.label(spec)] }
}

// In the plain extension, each with its own `where`: the symbol is then the one Apple's has.
extension AxisValueLabel {
    public init(
        centered: Bool? = nil, anchor: UnitPoint? = nil, multiLabelAlignment: Alignment? = nil,
        collisionResolution: AxisValueLabelCollisionResolution = .automatic, offsetsMarks: Bool? = nil,
        orientation: AxisValueLabelOrientation = .automatic, horizontalSpacing: CGFloat? = nil,
        verticalSpacing: CGFloat? = nil
    ) where Content == Never {
        spec = AxisLabelSpec(
            centered: centered, anchor: anchor, alignment: multiLabelAlignment, collision: collisionResolution,
            offsetsMarks: offsetsMarks, orientation: orientation, horizontalSpacing: horizontalSpacing,
            verticalSpacing: verticalSpacing)
    }

    public init<Format: FormatStyle>(
        format: Format, centered: Bool? = nil, anchor: UnitPoint? = nil, multiLabelAlignment: Alignment? = nil,
        collisionResolution: AxisValueLabelCollisionResolution = .automatic, offsetsMarks: Bool? = nil,
        orientation: AxisValueLabelOrientation = .automatic, horizontalSpacing: CGFloat? = nil,
        verticalSpacing: CGFloat? = nil
    ) where Content == Never, Format.FormatInput: Plottable, Format.FormatOutput == String {
        self.init(
            centered: centered, anchor: anchor, multiLabelAlignment: multiLabelAlignment,
            collisionResolution: collisionResolution, offsetsMarks: offsetsMarks, orientation: orientation,
            horizontalSpacing: horizontalSpacing, verticalSpacing: verticalSpacing)
        spec.format = formatting(format)
    }
}

// In the plain extension, each with its own `where`: the symbol is then the one Apple's has.
extension AxisValueLabel {
    public init(
        _ titleKey: LocalizedStringKey, centered: Bool? = nil, anchor: UnitPoint? = nil,
        multiLabelAlignment: Alignment? = nil,
        collisionResolution: AxisValueLabelCollisionResolution = .automatic, offsetsMarks: Bool? = nil,
        orientation: AxisValueLabelOrientation = .automatic, horizontalSpacing: CGFloat? = nil,
        verticalSpacing: CGFloat? = nil
    ) where Content == Text {
        self.init(
            centered: centered, anchor: anchor, multiLabelAlignment: multiLabelAlignment,
            collisionResolution: collisionResolution, offsetsMarks: offsetsMarks, orientation: orientation,
            horizontalSpacing: horizontalSpacing, verticalSpacing: verticalSpacing,
            content: { Text(titleKey) })
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public init(
        _ titleResource: LocalizedStringResource, centered: Bool? = nil, anchor: UnitPoint? = nil,
        multiLabelAlignment: Alignment? = nil,
        collisionResolution: AxisValueLabelCollisionResolution = .automatic, offsetsMarks: Bool? = nil,
        orientation: AxisValueLabelOrientation = .automatic, horizontalSpacing: CGFloat? = nil,
        verticalSpacing: CGFloat? = nil
    ) where Content == Text {
        self.init(
            centered: centered,
            anchor: anchor,
            multiLabelAlignment: multiLabelAlignment,
            collisionResolution: collisionResolution,
            offsetsMarks: offsetsMarks,
            orientation: orientation,
            horizontalSpacing: horizontalSpacing,
            verticalSpacing: verticalSpacing,
            content: { Text(titleResource) }
        )
    }

    @_disfavoredOverload
    public init<S: StringProtocol>(
        _ title: S, centered: Bool? = nil, anchor: UnitPoint? = nil, multiLabelAlignment: Alignment? = nil,
        collisionResolution: AxisValueLabelCollisionResolution = .automatic, offsetsMarks: Bool? = nil,
        orientation: AxisValueLabelOrientation = .automatic, horizontalSpacing: CGFloat? = nil,
        verticalSpacing: CGFloat? = nil
    ) where Content == Text {
        self.init(
            centered: centered, anchor: anchor, multiLabelAlignment: multiLabelAlignment,
            collisionResolution: collisionResolution, offsetsMarks: offsetsMarks, orientation: orientation,
            horizontalSpacing: horizontalSpacing, verticalSpacing: verticalSpacing,
            content: { Text(title) })
    }
}

/// An axis mark with its looks changed.
struct LookedAxisMark<Base: AxisMark>: AxisMark, AxisMarkDescribing {
    var base: Base
    var change: (inout AxisLook) -> Void

    func pieces() -> [AxisPiece] {
        return axisPieces(of: base).map { piece in
            var piece = piece
            var look = piece.look
            change(&look)
            piece.look = look
            return piece
        }
    }
}

extension AxisMark {
    public func foregroundStyle<S: ShapeStyle>(_ style: S) -> some AxisMark {
        LookedAxisMark(base: self) { $0.style = $0.style ?? AnyShapeStyle(style) }
    }

    public func font(_ font: Font?) -> some AxisMark {
        LookedAxisMark(base: self) { $0.font = $0.font ?? font }
    }

    public func offset(x: CGFloat = 0, y: CGFloat = 0) -> some AxisMark {
        LookedAxisMark(base: self) {
            $0.offset.width += x
            $0.offset.height += y
        }
    }

    public func offset(_ offset: CGSize) -> some AxisMark { self.offset(x: offset.width, y: offset.height) }
}

/// Axis content drawn as one picture.
struct CompositedAxisContent<Base: AxisContent>: AxisContent, AxisDescribing {
    var base: Base
    var axisSpecs: [AxisMarksSpec] { Charts.axisSpecs(of: base) }
}

extension AxisContent {
    public func compositingLayer() -> some AxisContent { CompositedAxisContent(base: self) }

    /// The style is given the axis itself, which it draws anew.
    public func compositingLayer<V: View>(
        @ViewBuilder style: (PlaceholderContentView<Self>) -> V
    ) -> some AxisContent {
        CompositedAxisContent(base: self)
    }
}
