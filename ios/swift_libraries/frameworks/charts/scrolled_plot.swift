// A chart longer than its room: the plot is laid out at its full length and put in a scroll view.
//
// Used by the chart view when chartScrollableAxes and a visible domain ask for it.
// Uses the layout of chart_layout.swift and SwiftUI's ScrollView.
//
// Main parts, in order: the full length layout, the scrolled view, where it starts and what it reports.

import Foundation
import SwiftUI

/// The layout of the whole length, or nil when the chart does not need to scroll.
func scrolledLayout(
    _ whole: ChartLayout, _ records: [MarkRecord], _ settings: ChartSettings, _ measured: [String: CGSize]
) -> ChartLayout? {
    let scroll = settings.scroll
    guard !scroll.axes.isEmpty, !whole.data.isPolar else { return nil }
    func factor(_ scale: PlaceScale, _ visible: Double?) -> CGFloat {
        let length = scale.kind == .categories ? Double(scale.categories.count) : scale.high - scale.low
        guard let visible, visible > 0 else { return 1 }
        // More than this many screens long is more than a layer can hold.
        return CGFloat(min(max(length / visible, 1), 200))
    }
    let across = scroll.axes.contains(.horizontal) ? factor(whole.x, scroll.visibleX) : 1
    let down = scroll.axes.contains(.vertical) ? factor(whole.y, scroll.visibleY) : 1
    guard across > 1.001 || down > 1.001 else { return nil }
    let size = CGSize(
        width: whole.size.width + whole.plot.width * (across - 1),
        height: whole.size.height + whole.plot.height * (down - 1))
    return ChartLayout(
        records: records, settings: settings, size: size, measured: measured,
        density: CGSize(width: across, height: down), legendWidth: whole.size.width, pixels: whole.pixels)
}

extension PlaceScale {
    func shifted(by distance: CGFloat) -> PlaceScale {
        var scale = self
        scale.start += distance
        scale.end += distance
        return scale
    }

    /// Where a value begins: the start of a category's band, or the value's own place.
    func leadingPlace(_ value: PlotValue) -> CGFloat? {
        if kind == .categories { return band(value.name)?.low }
        return place(value)
    }
}

private struct ChartScrollProxyKey: EnvironmentKey {
    static var defaultValue: ChartProxy? { nil }
}

extension EnvironmentValues {
    /// The chart being scrolled, for its scroll target behavior.
    var chartScrollProxy: ChartProxy? {
        get { self[ChartScrollProxyKey.self] }
        set { self[ChartScrollProxyKey.self] = newValue }
    }
}

struct ScrolledPlot: View {
    let viewport: ChartLayout
    let content: ChartLayout
    let settings: ChartSettings
    @Binding var measured: [String: CGSize]
    @Binding var offset: CGPoint
    @State private var position = ScrollPosition()

    private var isAcross: Bool { settings.scroll.axes.contains(.horizontal) }
    private var isDown: Bool { settings.scroll.axes.contains(.vertical) }

    var body: some View {
        let plot = viewport.plot
        ChartPlacing {
            // What stays put: the plot's ground and the lines of the axis that does not move.
            PlotLayer(
                layout: viewport, marks: [], lines: viewport.lines.filter { $0.isX ? !isAcross : !isDown },
                styles: settings.plotStyles)
            scrolled.placed(plot.origin, width: shownSize.width, height: shownSize.height)
        }
        .placed(.zero, width: viewport.size.width, height: viewport.size.height)
    }

    /// The plot and the labels of the axes that move with it.
    private var shownSize: CGSize {
        let plot = viewport.plot
        return CGSize(
            width: plot.width + (isDown ? viewport.size.width - plot.maxX : 0),
            height: plot.height + (isAcross ? viewport.size.height - plot.maxY : 0))
    }

    private var scrolled: some View {
        let inner = content.plot
        let marks = MarkGeometry(content).drawn()
        let extra = CGSize(width: shownSize.width - viewport.plot.width,
                           height: shownSize.height - viewport.plot.height)
        let labels = content.labels.filter { $0.isX ? isAcross : isDown }
        let proxy = ChartProxy(layout: content, anchor: nil, selection: settings.selection)
        return ScrollView(settings.scroll.axes, showsIndicators: false) {
            ChartPlacing {
                PlotLayer(
                    layout: content, marks: marks, lines: content.lines.filter { $0.isX ? isAcross : isDown },
                    styles: [], isAnchor: false)
                AxisLabels(labels: labels, measured: $measured)
                    .placed(.zero, width: content.size.width, height: content.size.height)
                AnnotationViews(marks: marks, plot: inner, size: content.size)
                MarkElements(marks: marks, plot: inner)
            }
            .frame(width: content.size.width, height: content.size.height)
            .offset(x: -inner.minX, y: -inner.minY)
            .frame(width: inner.width + extra.width, height: inner.height + extra.height, alignment: .topLeading)
        }
        .scrollPosition($position)
        .onScrollGeometryChange(for: CGPoint.self, of: { $0.contentOffset }) { _, now in moved(to: now) }
        .environment(\.chartScrollProxy, proxy)
        .modifier(ChartScrollBehaviorModifier(behavior: settings.scroll.behavior))
        .onAppear { start() }
        .onChange(of: settings.scroll.x.read?()) { _, value in follow(value, nil) }
        .onChange(of: settings.scroll.y.read?()) { _, value in follow(nil, value) }
    }

    private func start() {
        let across = (settings.scroll.x.read?() ?? settings.scroll.x.initial).flatMap { content.x.leadingPlace($0) }
        // Upwards axes start at their low end, which is at the bottom.
        let lowest = content.plot.height - viewport.plot.height
        let value = settings.scroll.y.read?() ?? settings.scroll.y.initial
        var down = content.y.kind == .categories ? 0 : lowest
        if let value, let place = content.y.leadingPlace(value) {
            down = content.y.kind == .categories ? place : place - viewport.plot.height
        }
        let point = CGPoint(x: max(across ?? 0, 0), y: max(min(down, lowest), 0))
        offset = point
        position.scrollTo(point: point)
    }

    private func moved(to now: CGPoint) {
        offset = now
        if isAcross, let value = content.x.value(at: now.x + 0.5) { settings.scroll.x.write?(value) }
        if isDown {
            let edge = content.y.kind == .categories ? now.y + 0.5 : now.y + viewport.plot.height
            if let value = content.y.value(at: edge) { settings.scroll.y.write?(value) }
        }
    }

    /// Goes where the program's value now says, unless it is what the scrolling itself wrote there.
    private func follow(_ x: PlotValue?, _ y: PlotValue?) {
        if let x, content.x.value(at: offset.x + 0.5) != x, let place = content.x.leadingPlace(x) {
            position.scrollTo(point: CGPoint(x: place, y: offset.y))
        }
        if let y, content.y.value(at: offset.y + viewport.plot.height) != y, let place = content.y.leadingPlace(y) {
            let top = content.y.kind == .categories ? place : place - viewport.plot.height
            position.scrollTo(point: CGPoint(x: offset.x, y: top))
        }
    }
}
