// What a program's overlay, background or gesture can ask the chart: places, values, looks.
//
// Used by the chartOverlay, chartBackground and chartGesture closures and the scroll behaviors.
// Uses the layout of chart_layout.swift.
//
// Main parts, in order: places, values, looks, domains, selection and angles, the modifiers.

import Foundation
import SwiftUI

/// The chart as it is laid out. Places are counted from the plot's top left corner.
public struct ChartProxy {
    let layout: ChartLayout
    let anchor: Anchor<CGRect>?
    let selection: SelectionSetting

    public var plotAreaFrame: Anchor<CGRect> {
        guard let anchor else { fatalError("the plot has no place yet") }
        return anchor
    }

    public var plotAreaSize: CGSize { layout.plot.size }

    public func position<P: Plottable>(forX value: P) -> CGFloat? {
        return layout.x.kind == .empty ? nil : layout.x.place(plotValue(value))
    }

    public func position<P: Plottable>(forY value: P) -> CGFloat? {
        return layout.y.kind == .empty ? nil : layout.y.place(plotValue(value))
    }

    public func position<X: Plottable, Y: Plottable>(for point: (x: X, y: Y)) -> CGPoint? {
        guard let x = position(forX: point.x), let y = position(forY: point.y) else { return nil }
        return CGPoint(x: x, y: y)
    }

    private func range(_ value: PlotValue, _ scale: PlaceScale) -> ClosedRange<CGFloat>? {
        if scale.kind == .categories {
            return scale.band(value.name).map { $0.low...($0.low + $0.length) }
        }
        return scale.place(value).map { $0...$0 }
    }

    public func positionRange<P: Plottable>(forX value: P) -> ClosedRange<CGFloat>? {
        return range(plotValue(value), layout.x)
    }

    public func positionRange<P: Plottable>(forY value: P) -> ClosedRange<CGFloat>? {
        return range(plotValue(value), layout.y)
    }

    public func positionRange<X: Plottable, Y: Plottable>(for point: (x: X, y: Y)) -> CGRect? {
        guard let x = positionRange(forX: point.x), let y = positionRange(forY: point.y) else { return nil }
        return CGRect(x: x.lowerBound, y: y.lowerBound, width: x.upperBound - x.lowerBound,
                      height: y.upperBound - y.lowerBound)
    }

    public func value<P: Plottable>(atX position: CGFloat, as: P.Type = P.self) -> P? {
        return layout.x.value(at: position).flatMap { typedValue($0, as: P.self) }
    }

    public func value<P: Plottable>(atY position: CGFloat, as: P.Type = P.self) -> P? {
        return layout.y.value(at: position).flatMap { typedValue($0, as: P.self) }
    }

    public func value<X: Plottable, Y: Plottable>(at position: CGPoint, as: (X, Y).Type = (X, Y).self) -> (X, Y)? {
        guard let x = value(atX: position.x, as: X.self), let y = value(atY: position.y, as: Y.self) else {
            return nil
        }
        return (x, y)
    }
}

extension ChartProxy {
    public var plotFrame: Anchor<CGRect>? { anchor }
    public var plotContainerFrame: Anchor<CGRect>? { anchor }
    public var plotSize: CGSize { layout.plot.size }
}

extension ChartProxy {
    private func known<Look>(_ value: PlotValue, _ scale: LookScale<Look>) -> Bool {
        if scale.numbers != nil, case .number = value { return true }
        return scale.values.contains { $0.name == value.name }
    }

    public func foregroundStyle<P: Plottable>(for value: P) -> AnyShapeStyle? {
        let plain = plotValue(value)
        return known(plain, layout.looks.style) ? layout.looks.style(for: plain) : nil
    }

    public func lineStyle<P: Plottable>(for value: P) -> StrokeStyle? {
        let plain = plotValue(value)
        return known(plain, layout.looks.lineStyle) ? layout.looks.dashing(for: plain) : nil
    }

    public func symbol<P: Plottable>(for value: P) -> AnyChartSymbolShape? {
        let plain = plotValue(value)
        return known(plain, layout.looks.symbol) ? layout.looks.symbolShape(for: plain) : nil
    }

    public func symbolSize<P: Plottable>(for value: P) -> CGFloat? {
        let plain = plotValue(value)
        return known(plain, layout.looks.symbolSize) ? layout.looks.area(for: plain) : nil
    }
}

extension ChartProxy {
    private func domain<P: Plottable>(_ scale: PlaceScale, _ type: P.Type) -> [P] {
        switch scale.kind {
        case .empty: return []
        case .categories: return scale.categories.compactMap { typedValue(.category($0), as: type) }
        case .numbers: return [scale.low, scale.high].compactMap { typedValue(.number($0), as: type) }
        case .dates:
            return [scale.low, scale.high].compactMap {
                typedValue(.date(Date(timeIntervalSinceReferenceDate: $0)), as: type)
            }
        }
    }

    private func domain<Look, P: Plottable>(_ scale: LookScale<Look>, _ type: P.Type) -> [P] {
        if let numbers = scale.numbers {
            return [numbers.lowerBound, numbers.upperBound].compactMap { typedValue(.number($0), as: type) }
        }
        return scale.values.compactMap { typedValue($0, as: type) }
    }

    public func xDomain<P: Plottable>(dataType: P.Type) -> [P] { domain(layout.x, dataType) }
    public func yDomain<P: Plottable>(dataType: P.Type) -> [P] { domain(layout.y, dataType) }
    public func foregroundStyleDomain<P: Plottable>(dataType: P.Type) -> [P] { domain(layout.looks.style, dataType) }
    public func symbolDomain<P: Plottable>(dataType: P.Type) -> [P] { domain(layout.looks.symbol, dataType) }
    public func symbolSizeDomain<P: Plottable>(dataType: P.Type) -> [P] {
        domain(layout.looks.symbolSize, dataType)
    }
    public func lineStyleDomain<P: Plottable>(dataType: P.Type) -> [P] { domain(layout.looks.lineStyle, dataType) }
}

extension ChartProxy {
    public func selectXValue(at xPosition: CGFloat) {
        selection.x?(layout.x.value(at: xPosition))
    }

    public func selectYValue(at yPosition: CGFloat) {
        selection.y?(layout.y.value(at: yPosition))
    }

    public func selectXRange(from: CGFloat, to: CGFloat) {
        selection.xRange?(layout.x.value(at: from), layout.x.value(at: to))
    }

    public func selectYRange(from: CGFloat, to: CGFloat) {
        selection.yRange?(layout.y.value(at: from), layout.y.value(at: to))
    }

    public func selectAngleValue(at angle: Angle) {
        selection.angle?(angleValue(angle))
    }

    /// The angle of a point around the plot's middle, from twelve o'clock clockwise.
    public func angle(at position: CGPoint) -> Angle {
        let center = CGPoint(x: layout.plot.width / 2, y: layout.plot.height / 2)
        return .radians(Double(angleAround(center, position)))
    }

    public func value<P: Plottable>(atAngle angle: Angle, as: P.Type = P.self) -> P? {
        return angleValue(angle).flatMap { typedValue($0, as: P.self) }
    }

    /// How far into the sectors' amounts, counted around the circle, an angle reaches.
    private func angleValue(_ angle: Angle) -> PlotValue? {
        let amounts = layout.data.marks.compactMap { mark in
            mark.record.kind == .sector ? mark.record.angle?.value.number.map(abs) : nil
        }
        let total = amounts.reduce(0, +)
        guard total > 0 else { return nil }
        // In degrees, so that a quarter turn gives a quarter of the amounts exactly.
        var turn = angle.degrees.truncatingRemainder(dividingBy: 360)
        if turn < 0 { turn += 360 }
        return .number(total * turn / 360)
    }
}

extension View {
    public func chartOverlay<V: View>(
        alignment: Alignment = .center, @ViewBuilder content: @escaping (ChartProxy) -> V
    ) -> some View {
        changingChart { $0.overlays.append(ProxyLayer(alignment: alignment, content: { AnyView(content($0)) })) }
    }

    public func chartBackground<V: View>(
        alignment: Alignment = .center, @ViewBuilder content: @escaping (ChartProxy) -> V
    ) -> some View {
        changingChart {
            $0.backgrounds.append(ProxyLayer(alignment: alignment, content: { AnyView(content($0)) }))
        }
    }
}
