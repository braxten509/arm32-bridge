// Draws the plot: the axes' lines and the marks, inside whatever the program's plot style puts around it.
//
// Used by the chart view and the scrolled plot.
// Uses the drawn marks of mark_geometry.swift.
//
// Main parts, in order: the plot view, the canvas, the runs of marks that are composited together.

import Foundation
import SwiftUI

/// The plot, as large as the plot's rectangle; the marks may reach beyond it.
struct PlotLayer: View {
    let layout: ChartLayout
    let marks: [DrawnMark]
    let lines: [AxisStroke]
    let styles: [(ChartPlotContent) -> AnyView]
    /// Tells where the plot is to those who ask the chart proxy.
    var isAnchor = true

    var body: some View {
        let plot = layout.plot
        var shown = AnyView(
            Color.clear.overlay(alignment: .topLeading) {
                drawing
                    .frame(width: layout.size.width, height: layout.size.height, alignment: .topLeading)
                    .offset(x: -plot.minX, y: -plot.minY)
            })
        for style in styles { shown = style(ChartPlotContent(plot: shown)) }
        return shown
            .anchorPreference(key: PlotAnchorKey.self, value: .bounds) { isAnchor ? $0 : nil }
            .placed(plot.origin, width: layout.shownPlot.width, height: layout.shownPlot.height)
    }

    private var drawing: some View {
        let geometry = MarkGeometry(layout)
        let origin = layout.plot.origin
        let runs = composited(marks)
        return ZStack(alignment: .topLeading) {
            Canvas { context, _ in
                for line in lines {
                    let path = Charts.placed(line, pixels: context.environment.displayScale)
                    context.stroke(straight: path, isDown: line.isX, with: .style(line.style), style: line.stroke)
                }
            }
            ForEach(0..<runs.count, id: \.self) { index in
                layer(runs[index], geometry, origin)
            }
            ForEach(marks.filter { $0.symbol?.view != nil }) { mark in
                if let symbol = mark.symbol, let view = symbol.view {
                    view
                        .foregroundStyle(mark.style)
                        .opacity(mark.record.opacity)
                        .position(x: origin.x + symbol.center.x, y: origin.y + symbol.center.y)
                }
            }
        }
    }

    private func layer(_ run: [DrawnMark], _ geometry: MarkGeometry, _ origin: CGPoint) -> AnyView {
        let canvas = AnyView(
            Canvas { context, _ in
                context.translateBy(x: origin.x, y: origin.y)
                for mark in run { paint(mark, context, geometry) }
            })
        return run.first?.record.composite?.style?(canvas) ?? canvas
    }

    private func composited(_ marks: [DrawnMark]) -> [[DrawnMark]] {
        var runs: [[DrawnMark]] = []
        for mark in marks {
            if let last = runs.last?.last, last.record.composite?.id == mark.record.composite?.id {
                runs[runs.count - 1].append(mark)
            } else {
                runs.append([mark])
            }
        }
        return runs
    }
}

/// An axis line moved across itself so that its edges fall on whole pixels, then by the program's offset.
func placed(_ line: AxisStroke, pixels: CGFloat) -> Path {
    var shift = line.pixelOffset
    if line.snapsToPixel {
        let bounds = line.path.boundingRect
        let edge = (line.isX ? bounds.midX : bounds.midY) - line.stroke.lineWidth / 2
        shift += (edge * pixels).rounded() / pixels - edge
    }
    return line.path.offsetBy(dx: line.isX ? shift : 0, dy: line.isX ? 0 : shift)
}

private func paint(_ mark: DrawnMark, _ context: GraphicsContext, _ geometry: MarkGeometry) {
    let record = mark.record
    guard mark.symbol?.view == nil, !mark.path.isEmpty else { return }
    var context = context
    context.opacity *= record.opacity
    if let mask = geometry.mask(of: record) { context.clip(to: mask) }
    if let clip = record.clip { context.clip(to: clip.shape(mark.bounds), style: clip.style) }
    if record.blur > 0 { context.addFilter(.blur(radius: record.blur)) }
    for shadow in record.shadows {
        context.addFilter(.shadow(color: shadow.color, radius: shadow.radius, x: shadow.x, y: shadow.y))
    }
    let shading = GraphicsContext.Shading.style(mark.style)
    if let stroke = mark.stroke {
        context.stroke(mark.path, with: shading, style: stroke)
    } else if record.alignsWithPlot == true {
        context.clip(to: mark.path)
        context.fill(Path(CGRect(x: 0, y: 0, width: geometry.width, height: geometry.height)), with: shading)
    } else if isSquare(record) {
        // Apple clips a bar to its own outline, which a rectangle mark is not.
        context.fill(upright: mark.bounds, with: shading, isClipped: record.kind == .bar)
    } else {
        context.fill(mark.path, with: shading)
    }
}

/// Whether the mark is a plain rectangle: no rounded corners, blur or shadow.
private func isSquare(_ record: MarkRecord) -> Bool {
    guard record.kind == .bar || record.kind == .rectangle, record.blur <= 0, record.shadows.isEmpty else {
        return false
    }
    return (record.cornerRadius ?? 0) <= 0
}
