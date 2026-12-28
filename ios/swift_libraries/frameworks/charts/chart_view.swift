// The chart: the view a program puts on screen.
//
// Used by programs. Uses the layout of chart_layout.swift, the plot of plot_layer.swift, the proxy of
// chart_proxy.swift and the scrolled plot of scrolled_plot.swift.
//
// Main parts, in order: Chart, the view that measures its room, the view that puts the chart together.

import Foundation
@_spi(GameBridge) import SwiftUI

/// A chart of marks.
public struct Chart<Content: ChartContent>: View {
    let content: Content

    nonisolated public init(@ChartContentBuilder content: () -> Content) { self.content = content() }

    @usableFromInline
    var actualBody: some View { ChartRoot(records: marks(of: content)) }

    public var body: some View { actualBody }
}

extension Chart {
    /// A chart with the same kind of mark for each element of a collection.
    nonisolated public init<Data: RandomAccessCollection, C: ChartContent>(
        _ data: Data, @ChartContentBuilder content: @escaping (Data.Element) -> C
    ) where Content == ForEach<Data, Data.Element.ID, C>, Data.Element: Identifiable {
        self.content = chartRows(data, id: \Data.Element.id, content: content)
    }

    nonisolated public init<Data: RandomAccessCollection, ID: Hashable, C: ChartContent>(
        _ data: Data, id: KeyPath<Data.Element, ID>, @ChartContentBuilder content: @escaping (Data.Element) -> C
    ) where Content == ForEach<Data, ID, C> {
        self.content = chartRows(data, id: id, content: content)
    }
}

extension Chart: @unchecked Sendable {}

struct PlotAnchorKey: PreferenceKey {
    static var defaultValue: Anchor<CGRect>? { nil }
    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) {
        value = value ?? nextValue()
    }
}

/// Reads the settings and the room given, and lays the chart out in it.
struct ChartRoot: View {
    let records: [MarkRecord]
    @Environment(\.chartSettings) private var settings
    @Environment(\.displayScale) private var pixels
    @State private var offset = CGPoint.zero

    var body: some View {
        GeometryReader { geometry in
            // The program's own views are measured first, so that the first layout is the right one.
            _SizingReader { sizeOf in picture(geometry.size, sizeOf) }
        }
        // What a chart takes when nothing says how large it is to be.
        .frame(idealWidth: 100, idealHeight: 100)
    }

    private func picture(_ size: CGSize, _ sizeOf: (AnyView, ProposedViewSize) -> CGSize) -> ChartPicture {
        let whole = ChartLayout(
            records: records, settings: settings, size: size, pixels: pixels, sizeOf: sizeOf)
        let content = scrolledLayout(whole, records, settings, sizeOf)
        return ChartPicture(whole: whole, content: content, settings: settings, size: size, offset: $offset)
    }
}

private struct ChartPicture: View {
    let whole: ChartLayout
    /// The layout of the whole length of a chart that scrolls.
    let content: ChartLayout?
    let settings: ChartSettings
    let size: CGSize
    @Binding var offset: CGPoint

    var body: some View {
        // What the proxy and the gestures see: the places as they are now on screen.
        var seen = whole
        if let content {
            seen.x = content.x.shifted(by: -offset.x)
            seen.y = content.y.shifted(by: -offset.y)
        }
        let shown = content == nil ? MarkGeometry(whole).drawn() : []
        return ChartPlacing {
            if let content {
                ScrolledPlot(viewport: whole, content: content, settings: settings, offset: $offset)
            } else {
                PlotLayer(layout: whole, marks: shown, lines: whole.lines, styles: settings.plotStyles)
            }
            axisLabels(of: whole, isX: true, hidden: content != nil && settings.scroll.axes.contains(.horizontal))
            axisLabels(of: whole, isX: false, hidden: content != nil && settings.scroll.axes.contains(.vertical))
            titles(whole)
            legend(whole)
            if content == nil {
                AnnotationViews(marks: shown, plot: whole.plot, size: size)
                MarkElements(marks: shown, plot: whole.plot)
            }
        }
        .accessibilityChartDescriptor(ChartDescription(layout: whole, marks: shown))
        .backgroundPreferenceValue(PlotAnchorKey.self) { anchor in
            ProxyLayers(layers: settings.backgrounds, proxy: proxy(seen, shown, anchor))
        }
        .overlayPreferenceValue(PlotAnchorKey.self) { anchor in
            ZStack(alignment: .topLeading) {
                SelectionLayer(proxy: proxy(seen, shown, anchor), plot: seen.plot, settings: settings)
                ProxyLayers(layers: settings.overlays, proxy: proxy(seen, shown, anchor))
            }
        }
    }

    private func proxy(_ layout: ChartLayout, _ marks: [DrawnMark], _ anchor: Anchor<CGRect>?) -> ChartProxy {
        return ChartProxy(layout: layout, anchor: anchor, selection: settings.selection)
    }

    @ViewBuilder
    private func axisLabels(of layout: ChartLayout, isX: Bool, hidden: Bool) -> some View {
        let axis = isX ? settings.xAxis : settings.yAxis
        let labels = hidden ? [] : layout.labels.filter { $0.isX == isX }
        if !labels.isEmpty {
            let group = AxisLabels(labels: labels)
            if let style = axis.style {
                style(ChartAxisContent(axis: AnyView(group)))
                    .placed(.zero, width: size.width, height: size.height)
            } else {
                group.placed(.zero, width: size.width, height: size.height)
            }
        }
    }

    @ViewBuilder
    private func titles(_ layout: ChartLayout) -> some View {
        if let title = settings.xAxis.title, settings.xAxis.hidden != true {
            AxisTitleView(
                title: title, frame: layout.xTitleFrame, isUpright: false, usual: .leading,
                toward: title.position.place == .top ? .bottom : .top)
        }
        if let title = settings.yAxis.title, settings.yAxis.hidden != true {
            // Upright, a title is turned a quarter back: its foot then faces right, its head left.
            let place = title.position.place
            let upright = place == .leading || place == .trailing
            AxisTitleView(
                title: title, frame: layout.yTitleFrame, isUpright: upright,
                usual: upright ? .center : .trailing,
                toward: place == .trailing || place == .bottom ? .top : .bottom)
        }
    }

    @ViewBuilder
    private func legend(_ layout: ChartLayout) -> some View {
        let setting = settings.legend
        let frame = layout.legendFrame
        let column = setting.position.place == .leading || setting.position.place == .trailing
        if setting.hidden != true {
            if let content = setting.content {
                content.placed(CGPoint(x: frame.minX, y: frame.minY), width: frame.width)
            } else if !layout.legend.isEmpty {
                LegendView(
                    entries: layout.legend, width: frame.width, column: column,
                    alignment: setting.alignment
                )
                .placed(CGPoint(x: frame.minX, y: frame.minY), width: frame.width, height: frame.height)
            }
        }
    }
}

/// The program's views under or over the chart, each with the whole chart's room.
private struct ProxyLayers: View {
    let layers: [ProxyLayer]
    let proxy: ChartProxy

    var body: some View {
        ZStack {
            ForEach(0..<layers.count, id: \.self) { index in
                layers[index].content(proxy)
                    .environment(\.chartSettings, ChartSettings())
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: layers[index].alignment)
            }
        }
    }
}
