// The modifiers that change how marks look: styles, symbols, sizes, offsets, effects.
//
// Used by programs on marks and groups of marks.
// Uses the changes of chart_content.swift on the records of mark_record.swift.
//
// Main parts, in order: styles, places and sizes, symbols, offsets, corners and interpolation, effects, masks
// and composites.

import Foundation
import SwiftUI

extension ChartContent {
    nonisolated public func foregroundStyle<S: ShapeStyle>(_ style: S) -> some ChartContent {
        changingMarks { if $0.style == nil && $0.styleBy == nil { $0.style = AnyShapeStyle(style) } }
    }

    /// Gives each value of the data a style of its own, named in the legend.
    nonisolated public func foregroundStyle<D: Plottable>(by value: PlottableValue<D>) -> some ChartContent {
        changingMarks { if $0.style == nil && $0.styleBy == nil { $0.styleBy = value.channel } }
    }

    nonisolated public func alignsMarkStylesWithPlotArea(_ aligns: Bool = true) -> some ChartContent {
        changingMarks { $0.alignsWithPlot = $0.alignsWithPlot ?? aligns }
    }

    nonisolated public func position<P: Plottable>(
        by value: PlottableValue<P>, axis: Axis? = nil, span: MarkDimension = .automatic
    ) -> some ChartContent {
        changingMarks {
            guard $0.positionBy == nil else { return }
            $0.positionBy = value.channel
            $0.positionAxis = axis
            $0.positionSpan = span
        }
    }

    nonisolated public func opacity(_ value: Double) -> some ChartContent {
        changingMarks { $0.opacity *= value }
    }

    nonisolated public func clipShape(_ shape: some Shape, style: FillStyle = FillStyle()) -> some ChartContent {
        changingMarks { if $0.clip == nil { $0.clip = ({ shape.path(in: $0) }, style) } }
    }

    nonisolated public func lineStyle(_ style: StrokeStyle) -> some ChartContent {
        changingMarks { if $0.lineStyle == nil && $0.lineStyleBy == nil { $0.lineStyle = style } }
    }

    nonisolated public func lineStyle<D: Plottable>(by value: PlottableValue<D>) -> some ChartContent {
        changingMarks { if $0.lineStyle == nil && $0.lineStyleBy == nil { $0.lineStyleBy = value.channel } }
    }

    nonisolated public func symbol<S: ChartSymbolShape>(_ symbol: S) -> some ChartContent {
        changingMarks { if !$0.hasSymbol { $0.symbolShape = AnyChartSymbolShape(symbol) } }
    }

    nonisolated public func symbol<D: Plottable>(by value: PlottableValue<D>) -> some ChartContent {
        changingMarks { if !$0.hasSymbol { $0.symbolBy = value.channel } }
    }

    public func symbol<V: View>(@ViewBuilder symbol: () -> V) -> some ChartContent {
        let shown = symbol()
        return changingMarks { if !$0.hasSymbol { $0.symbolView = { AnyView(shown) } } }
    }

    /// The area of the symbol in square points.
    nonisolated public func symbolSize(_ area: CGFloat) -> some ChartContent {
        changingMarks { if !$0.hasSymbolSize { $0.symbolSize = squareOfArea(area) } }
    }

    nonisolated public func symbolSize(_ size: CGSize) -> some ChartContent {
        changingMarks { if !$0.hasSymbolSize { $0.symbolSize = size } }
    }

    nonisolated public func symbolSize<D: Plottable>(by value: PlottableValue<D>) -> some ChartContent {
        changingMarks { if !$0.hasSymbolSize { $0.symbolSizeBy = value.channel } }
    }

    nonisolated public func offset(x: CGFloat = 0, y: CGFloat = 0) -> some ChartContent {
        changingMarks { $0.offsets.add(x, x, y, y) }
    }

    nonisolated public func offset(_ value: CGSize) -> some ChartContent {
        offset(x: value.width, y: value.height)
    }

    nonisolated public func offset(x: CGFloat = 0, yStart: CGFloat = 0, yEnd: CGFloat = 0) -> some ChartContent {
        changingMarks { $0.offsets.add(x, x, yStart, yEnd) }
    }

    nonisolated public func offset(xStart: CGFloat = 0, xEnd: CGFloat = 0, y: CGFloat = 0) -> some ChartContent {
        changingMarks { $0.offsets.add(xStart, xEnd, y, y) }
    }

    nonisolated public func offset(
        xStart: CGFloat = 0, xEnd: CGFloat = 0, yStart: CGFloat = 0, yEnd: CGFloat = 0
    ) -> some ChartContent {
        changingMarks { $0.offsets.add(xStart, xEnd, yStart, yEnd) }
    }

    nonisolated public func cornerRadius(
        _ radius: CGFloat, style: RoundedCornerStyle = .continuous
    ) -> some ChartContent {
        changingMarks {
            guard $0.cornerRadius == nil else { return }
            $0.cornerRadius = radius
            $0.cornerStyle = style
        }
    }

    nonisolated public func interpolationMethod(_ method: InterpolationMethod) -> some ChartContent {
        changingMarks { $0.interpolation = $0.interpolation ?? method }
    }

    nonisolated public func blur(radius: CGFloat) -> some ChartContent {
        changingMarks { $0.blur += radius }
    }

    nonisolated public func shadow(
        color: Color = Color(.sRGBLinear, white: 0, opacity: 0.33), radius: CGFloat, x: CGFloat = 0, y: CGFloat = 0
    ) -> some ChartContent {
        changingMarks { $0.shadows.append(MarkShadow(color: color, radius: radius, x: x, y: y)) }
    }

    nonisolated public func zIndex(_ value: Double) -> some ChartContent {
        changingMarks { $0.zIndex = $0.zIndex ?? value }
    }

    /// Shows the marks only where the marks of another content are.
    public func mask<C: ChartContent>(@ChartContentBuilder content: () -> C) -> some ChartContent {
        let shaping = content()
        return MaskedContent(content: self, mask: shaping)
    }

    public func compositingLayer() -> some ChartContent {
        let layer = MarkComposite(id: UUID())
        return changingMarks { $0.composite = $0.composite ?? layer }
    }

    /// The style is given the marks as one picture, which it changes as it does any view.
    public func compositingLayer<V: View>(
        style: (PlaceholderContentView<Self>) -> V
    ) -> some ChartContent {
        let layer = MarkComposite(id: UUID(), style: styledStandIn(style))
        return changingMarks { $0.composite = $0.composite ?? layer }
    }

    /// The same with the picture handed over as any view, as programs built for earlier releases ask.
    @_disfavoredOverload
    public func compositingLayer<V: View>(style: (AnyView) -> V) -> some ChartContent {
        let styled = style(AnyView(LatePicture()))
        let layer = MarkComposite(id: UUID(), style: { AnyView(styled.environment(\.chartLayerPicture, $0)) })
        return changingMarks { $0.composite = $0.composite ?? layer }
    }

    /// Names a content, as `id(_:)` names a view. This chart draws anew each time and needs no names.
    public func id<ID: Hashable>(_ id: ID) -> some ChartContent {
        changingMarks { _ in }
    }
}

/// Stands where a composited picture will be, which is only known once the chart is laid out.
private struct LatePicture: View {
    @Environment(\.chartLayerPicture) private var picture
    var body: some View { picture }
}

private struct ChartLayerPictureKey: EnvironmentKey {
    static var defaultValue: AnyView { AnyView(EmptyView()) }
}

private extension EnvironmentValues {
    var chartLayerPicture: AnyView {
        get { self[ChartLayerPictureKey.self] }
        set { self[ChartLayerPictureKey.self] = newValue }
    }
}

/// Builds the program's styled view around a stand-in now, and fills the stand-in later.
///
/// SwiftUI hands out a stand-in only through `animation(_:body:)`; its type parameter is a name alone.
@MainActor
private func styledStandIn<Value, Styled: View>(
    _ style: (PlaceholderContentView<Value>) -> Styled
) -> (AnyView) -> AnyView {
    var result: Styled?
    _ = LatePicture().animation(nil) { standIn -> Color in
        result = style(unsafeBitCast(standIn, to: PlaceholderContentView<Value>.self))
        return Color.clear
    }
    guard let styled = result else { return { $0 } }
    return { picture in AnyView(styled.environment(\.chartLayerPicture, picture)) }
}

/// Content seen through other content.
struct MaskedContent<Content: ChartContent, Mask: ChartContent>: ChartContent {
    typealias Body = Never
    let content: Content
    let mask: Mask

    static func _collectChartContent(
        content: MaskedContent<Content, Mask>, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        var all = marks(of: content.content)
        let shaping = marks(of: content.mask)
        for index in all.indices { all[index].masks += shaping }
        return _ChartContentCollectOutputs(marks: all)
    }
}

extension MarkRecord {
    var hasSymbol: Bool { symbolShape != nil || symbolView != nil || symbolBy != nil }
    var hasSymbolSize: Bool { symbolSize != nil || symbolSizeBy != nil }
}

extension MarkOffsets {
    mutating func add(_ startX: CGFloat, _ endX: CGFloat, _ startY: CGFloat, _ endY: CGFloat) {
        xStart += startX
        xEnd += endX
        yStart += startY
        yEnd += endY
    }
}

/// The square whose area a symbol size names.
func squareOfArea(_ area: CGFloat) -> CGSize {
    let side = max(area, 0).squareRoot()
    return CGSize(width: side, height: side)
}
