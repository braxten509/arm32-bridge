// Divides the chart's room among plot, axis labels, titles and legend, and places the axes' lines and labels.
//
// Used by the chart view and the chart proxy.
// Uses the prepared data, the scales, the axis pieces and the legend's measure of legend_view.swift.
//
// Main parts, in order: what a layout holds, scales, axis labels and lines, the room around the plot.

import Foundation
import SwiftUI
import UIKit

struct AxisStroke {
    var path: Path
    var stroke: StrokeStyle
    var style: AnyShapeStyle
    /// Whether it belongs to the x axis, and so moves with the content of a chart scrolled sideways.
    var isX = true
    var snapsToPixel = false
    var pixelOffset: CGFloat = 0
}

struct AxisText {
    var key: String
    var isX: Bool
    var text: String?
    var content: AnyView?
    var font: Font?
    var style: AnyShapeStyle
    /// Where the label's `anchor` point goes, in the chart's coordinates.
    var point: CGPoint = .zero
    var anchor: UnitPoint = .center
    var widest: CGFloat?
    var turn = 0.0
    var size: CGSize = .zero
    /// The value labelled, and the one after it for a label set between the two.
    var at: PlotValue
    var next: PlotValue?
    var spacing: CGSize
    var offset: CGSize
    var side: AxisMarkPosition.Side
    var collision: AxisValueLabelCollisionResolution.Form
    /// Written inside the plot, above a category's marks.
    var isInside = false
    var isCentered = false
    var band: CGFloat = 0
    var givenAnchor: UnitPoint?
}

private struct AxisLine {
    var isTick: Bool
    var isX: Bool
    var side: AxisMarkPosition.Side
    var at: PlotValue
    /// Which edge between categories the line runs along, counted from the first.
    var edge: Int?
    var spec: AxisLineSpec
    var look: AxisLook
    var labelLength: CGFloat = 0
}

struct ChartLayout {
    var size: CGSize
    var plot = CGRect.zero
    var data: ChartData
    var x: PlaceScale
    var y: PlaceScale
    var looks: LookScales
    var lines: [AxisStroke] = []
    var labels: [AxisText] = []
    var legendFrame = CGRect.zero
    var legend: [LegendEntry] = []
    /// The size of a legend of the program's own, once it has been drawn.
    var ownLegendSize: CGSize?
    var legendWidth: CGFloat
    var xTitleFrame = CGRect.zero
    var yTitleFrame = CGRect.zero
    /// How many pixels a point has where the chart is drawn.
    var pixels: CGFloat

    /// The plot as it shows: its sides are cut down to whole pixels, while the scales keep the full lengths.
    var shownPlot: CGRect {
        func cut(_ length: CGFloat) -> CGFloat { return (length * pixels + 1e-6).rounded(.down) / pixels }
        return CGRect(origin: plot.origin, size: CGSize(width: cut(plot.width), height: cut(plot.height)))
    }

    /// - Parameter sizeOf: the size one of the program's own views takes.
    /// - Parameter density: how many screens long a scrolled axis is, which gets as many times the marks.
    /// - Parameter legendWidth: the room the legend has, when that is less than the whole length.
    init(
        records: [MarkRecord], settings: ChartSettings, size: CGSize, pixels: CGFloat,
        density: CGSize = CGSize(width: 1, height: 1), legendWidth: CGFloat? = nil,
        sizeOf: (AnyView, ProposedViewSize) -> CGSize
    ) {
        self.size = size
        self.pixels = max(pixels, 1)
        self.legendWidth = legendWidth ?? size.width
        data = ChartData(records, settings, samples: max(Int(size.width), 32))
        x = PlaceScale(data.x, settings.x, isMarked: settings.xAxis.hidden != true)
        y = PlaceScale(data.y, settings.y, isMarked: settings.yAxis.hidden != true)
        x.density = density.width
        y.density = density.height
        looks = LookScales(records, settings)
        legend = settings.legend.hidden == true ? [] : legendEntries(looks, records)
        if settings.legend.hidden != true, let content = settings.legend.content {
            // A legend under or over the plot is offered the chart's length; one at a side, what it likes.
            let side = settings.legend.position.place
            let isAtSide = side == .leading || side == .trailing
            ownLegendSize = sizeOf(content, ProposedViewSize(width: isAtSide ? nil : self.legendWidth, height: nil))
        }

        let showX = !data.isPolar && settings.xAxis.hidden != true && x.kind != .empty
        let showY = !data.isPolar && settings.yAxis.hidden != true && y.kind != .empty
        var axisLines: [AxisLine] = []
        if showX { collect(isX: true, settings.xAxis, sizeOf, &axisLines) }
        if showY { collect(isX: false, settings.yAxis, sizeOf, &axisLines) }
        // A title is as thick as its view, in whole points.
        var xTitle: CGFloat = 0, yTitle: CGFloat = 0
        if let title = settings.xAxis.title, settings.xAxis.hidden != true {
            xTitle = sizeOf(AnyView(title.view), .unspecified).height.rounded(.up)
        }
        if let title = settings.yAxis.title, settings.yAxis.hidden != true {
            yTitle = sizeOf(AnyView(title.view), .unspecified).height.rounded(.up)
        }
        arrange(settings, axisLines, titleThickness: (xTitle, yTitle))
        placeScales(settings)
        placeLabels()
        placeLines(axisLines)
    }

    private mutating func collect(
        isX: Bool, _ setting: AxisSetting, _ sizeOf: (AnyView, ProposedViewSize) -> CGSize,
        _ axisLines: inout [AxisLine]
    ) {
        let scale = isX ? x : y
        let specs = setting.specs ?? [AxisMarksSpec(pieces: { _ in
            [.gridLine(AxisLineSpec()), .label(AxisLabelSpec())]
        })]
        for (number, spec) in specs.enumerated() {
            let (values, step) = scale.ticks(spec.values)
            var side = spec.position.side
            var isInside = false
            if side == .automatic {
                side = isX ? .bottom : .trailing
                if !isX && scale.kind == .categories {
                    side = .leading
                    isInside = true
                }
            }
            for (index, value) in values.enumerated() {
                guard scale.place(value) != nil else { continue }
                let band = scale.kind == .categories ? scale.bandLength : 0
                let pieces = spec.pieces(AxisValue(value: value, index: index, count: values.count))
                for piece in pieces {
                    switch piece {
                    case .gridLine(let line), .tick(let line):
                        var isTick = false
                        if case .tick = piece { isTick = true }
                        // Lines of categories run between them, unless asked to run through their middles.
                        var drawn = AxisLine(
                            isTick: isTick, isX: isX, side: side, at: value, spec: line, look: line.look)
                        if scale.kind == .categories && line.centered != true {
                            drawn.edge = index
                            axisLines.append(drawn)
                            if index == values.count - 1 {
                                drawn.edge = values.count
                                axisLines.append(drawn)
                            }
                        } else {
                            axisLines.append(drawn)
                        }
                    case .label(let label):
                        let key = "\(isX ? "x" : "y")\(number).\(index)"
                        let text = label.content == nil
                            ? (label.format?(value) ?? scale.name(value, step: step)) : nil
                        let fallback = text ?? scale.name(value, step: step)
                        var shown = AxisText(
                            key: key, isX: isX, text: text, content: label.content?(), font: label.look.font,
                            style: label.look.style ?? AnyShapeStyle(HierarchicalShapeStyle.secondary), at: value,
                            spacing: CGSize(width: label.horizontalSpacing ?? 4, height: label.verticalSpacing ?? 4),
                            offset: label.look.offset, side: side, collision: label.collision.form)
                        // The program's own views and fonts are measured; the chart's own words are worked out.
                        shown.size = shown.content == nil && shown.font == nil
                            ? labelSize(fallback) : sizeOf(AnyView(shown.view.fixedSize()), .unspecified)
                        shown.band = band
                        shown.isInside = isInside
                        shown.givenAnchor = label.anchor
                        shown.isCentered = label.centered ?? (scale.kind == .categories)
                        if scale.kind != .categories && label.centered == true && index + 1 < values.count {
                            shown.next = values[index + 1]
                        }
                        switch label.orientation.form {
                        case .vertical: shown.turn = -90
                        case .verticalReversed: shown.turn = 90
                        default: break
                        }
                        labels.append(shown)
                    }
                }
            }
        }
        for index in axisLines.indices where axisLines[index].isX == isX && axisLines[index].isTick {
            let sizes = labels.filter { $0.isX == isX }.map { isX ? $0.size.height : $0.size.width }
            axisLines[index].labelLength = sizes.max() ?? 0
        }
    }

    /// Takes the labels', titles' and legend's room off the chart; the rest is the plot.
    private mutating func arrange(
        _ settings: ChartSettings, _ axisLines: [AxisLine], titleThickness: (x: CGFloat, y: CGFloat)
    ) {
        var leading: CGFloat = 0, trailing: CGFloat = 0, top: CGFloat = 0, bottom: CGFloat = 0
        for label in labels where !label.isInside {
            let turned = label.turn == 0 ? label.size : CGSize(width: label.size.height, height: label.size.width)
            switch label.side {
            case .leading: leading = max(leading, (label.spacing.width + turned.width).rounded(.up))
            case .trailing: trailing = max(trailing, (label.spacing.width + turned.width).rounded(.up))
            case .top: top = max(top, (label.spacing.height + turned.height).rounded(.up))
            default: bottom = max(bottom, (label.spacing.height + turned.height).rounded(.up))
            }
        }
        // Ticks beside the plot take room of their own; those under it do not.
        for line in axisLines where line.isTick && !line.isX {
            if line.side == .leading {
                leading = max(leading, tickLength(line))
            } else {
                trailing = max(trailing, tickLength(line))
            }
        }

        // A title stands 8 points off.
        var xTitleSide: AnnotationPosition.Place?
        var yTitleSide: AnnotationPosition.Place?
        var xThick: CGFloat = 0, yThick: CGFloat = 0
        var topTitles: CGFloat = 0, bottomTitles: CGFloat = 0
        if let title = settings.xAxis.title, settings.xAxis.hidden != true {
            let side: AnnotationPosition.Place = title.position.place == .top ? .top : .bottom
            xTitleSide = side
            xThick = titleThickness.x
            let room = xThick + (title.spacing ?? 8)
            if side == .top { topTitles = max(topTitles, room) } else { bottomTitles = max(bottomTitles, room) }
        }
        if let title = settings.yAxis.title, settings.yAxis.hidden != true {
            let asked = title.position.place
            let side: AnnotationPosition.Place = [.leading, .trailing, .bottom].contains(asked) ? asked : .top
            yTitleSide = side
            yThick = titleThickness.y
            let room = yThick + (title.spacing ?? 8)
            switch side {
            case .leading: leading += room
            case .trailing: trailing += room
            case .bottom: bottomTitles = max(bottomTitles, room)
            default: topTitles = max(topTitles, room)
            }
        }
        top += topTitles
        bottom += bottomTitles

        let legendRoom = arrangeLegend(settings, &leading, &trailing, &top, &bottom)
        plot = CGRect(
            x: leading, y: top, width: max(size.width - leading - trailing, 1),
            height: max(size.height - top - bottom, 1))
        placeLegend(legendRoom)

        let floor = size.height - (legendRoom.side == .bottom ? legendRoom.taken : 0)
        if let xTitleSide {
            let y = xTitleSide == .top ? 0 : floor - xThick
            xTitleFrame = CGRect(x: 0, y: y, width: size.width, height: xThick)
        }
        switch yTitleSide {
        case .leading: yTitleFrame = CGRect(x: 0, y: plot.minY, width: yThick, height: plot.height)
        case .trailing:
            yTitleFrame = CGRect(x: size.width - yThick, y: plot.minY, width: yThick, height: plot.height)
        case .bottom: yTitleFrame = CGRect(x: 0, y: floor - yThick, width: size.width, height: yThick)
        case .top: yTitleFrame = CGRect(x: 0, y: 0, width: size.width, height: yThick)
        default: break
        }
    }

    private struct LegendRoom {
        /// The edge the legend stands at: the top, the bottom, a side, or over the plot.
        var side: AnnotationPosition.Place
        var size: CGSize
        /// How much of that edge's room it takes, with the space between it and the rest.
        var taken: CGFloat
    }

    /// Sets the legend's room aside; it lies below the plot and its labels unless it is asked elsewhere.
    private func arrangeLegend(
        _ settings: ChartSettings, _ leading: inout CGFloat, _ trailing: inout CGFloat, _ top: inout CGFloat,
        _ bottom: inout CGFloat
    ) -> LegendRoom {
        var side: AnnotationPosition.Place
        switch settings.legend.position.place {
        case .top, .topLeading, .topTrailing: side = .top
        case .leading: side = .leading
        case .trailing: side = .trailing
        case .overlay: side = .overlay
        default: side = .bottom
        }
        let across = side == .leading || side == .trailing
        let isOwn = settings.legend.content != nil
        var legendSize = CGSize.zero
        if isOwn && settings.legend.hidden != true {
            legendSize = ownLegendSize ?? CGSize(width: size.width, height: 14)
        } else if !legend.isEmpty {
            let room = across ? legendWidth / 3 : legendWidth
            legendSize = legendMeasure(legend, within: room, column: across, pixels: pixels)
        }
        guard legendSize.height > 0 else { return LegendRoom(side: side, size: .zero, taken: 0) }
        // The chart's own legend under or over the plot stands closer than one at a side or one given.
        // Apple's legend and its gap take 17.5 points at four pixels a point, 18.65 at one.
        let close = pixels < 2 ? 4.65 : (4.35 * pixels).rounded(.down) / pixels
        let spacing = settings.legend.spacing ?? (across || isOwn ? 8 : close)
        let taken = (across ? legendSize.width : legendSize.height) + spacing
        switch side {
        case .top: top += taken
        case .leading: leading += taken
        case .trailing: trailing += taken
        case .overlay: return LegendRoom(side: side, size: legendSize, taken: 0)
        default: bottom += taken
        }
        return LegendRoom(side: side, size: legendSize, taken: taken)
    }

    private mutating func placeLegend(_ room: LegendRoom) {
        let taken = room.size
        switch room.side {
        case .top: legendFrame = CGRect(x: plot.minX, y: 0, width: plot.width, height: taken.height)
        case .leading: legendFrame = CGRect(x: 0, y: plot.minY, width: taken.width, height: plot.height)
        case .trailing:
            legendFrame = CGRect(x: size.width - taken.width, y: plot.minY, width: taken.width, height: plot.height)
        default:
            legendFrame = CGRect(x: 0, y: size.height - taken.height, width: size.width, height: taken.height)
        }
    }

    /// Gives each scale its places, now that the plot's size is known.
    private mutating func placeScales(_ settings: ChartSettings) {
        (x.start, x.end) = ends(of: settings.x.range, length: plot.width, upwards: false)
        let upwards = y.kind != .categories
        (y.start, y.end) = ends(of: settings.y.range, length: plot.height, upwards: upwards)
        if y.kind == .categories && labels.contains(where: { !$0.isX && $0.isInside }) {
            y.bandInset = min(18, y.bandLength / 2)
        }
    }

    private func ends(
        of range: _ScaleRangeOutputs<CGFloat>?, length: CGFloat, upwards: Bool
    ) -> (CGFloat, CGFloat) {
        var start: CGFloat = upwards ? length : 0
        var end: CGFloat = upwards ? 0 : length
        guard let range else { return (start, end) }
        if range.usesPlotDimension {
            start += upwards ? -range.startPadding : range.startPadding
            end += upwards ? range.endPadding : -range.endPadding
        } else if range.values.count >= 2 {
            start = range.values[0]
            end = range.values[range.values.count - 1]
        }
        return (start, end)
    }

    private mutating func placeLabels() {
        var kept: [AxisText] = []
        var lastEnd: [String: CGFloat] = [:]
        for var label in labels {
            guard let place = labelPlace(label) else { continue }
            let scale = label.isX ? x : y
            if label.isX {
                let below = label.side != .top
                let edge = below ? plot.maxY + label.spacing.height : plot.minY - label.spacing.height
                if label.isCentered {
                    label.point = CGPoint(x: plot.minX + place, y: edge)
                    label.anchor = below ? .top : .bottom
                    if scale.kind == .categories && label.turn == 0 { label.widest = max(scale.bandLength - 2, 1) }
                } else {
                    label.point = CGPoint(x: plot.minX + place + label.spacing.width, y: edge)
                    label.anchor = below ? .topLeading : .bottomLeading
                }
            } else if label.isInside {
                let top = plot.minY + place - scale.bandLength / 2
                label.point = CGPoint(x: plot.minX + label.spacing.width, y: top + 2)
                label.anchor = .topLeading
            } else {
                let after = label.side == .trailing
                let edge = after ? plot.maxX + label.spacing.width : plot.minX - label.spacing.width
                label.point = CGPoint(x: edge, y: plot.minY + place)
                label.anchor = after ? .leading : .trailing
            }
            if let given = label.givenAnchor { label.anchor = given }
            label.point.x += label.offset.width
            label.point.y += label.offset.height

            // Labels that would run into the one before them are left out.
            if label.isX, label.turn == 0, scale.kind != .categories {
                if case .disabled = label.collision {} else {
                    let start = label.point.x - label.anchor.x * label.size.width
                    let row = String(label.key.prefix { $0 != "." })
                    if let end = lastEnd[row], start < end + 2 { continue }
                    lastEnd[row] = start + label.size.width
                }
            }
            kept.append(label)
        }
        labels = kept
    }

    /// A label's place along its axis, from the scale as it is now.
    private func labelPlace(_ label: AxisText) -> CGFloat? {
        let scale = label.isX ? x : y
        if scale.kind == .categories {
            guard let index = scale.categories.firstIndex(of: label.at.name) else { return nil }
            return min(scale.start, scale.end) + scale.bandLength * (CGFloat(index) + 0.5)
        }
        guard let place = scale.place(label.at) else { return nil }
        guard let next = label.next.flatMap({ scale.place($0) }) else { return place }
        return (place + next) / 2
    }

    private mutating func placeLines(_ axisLines: [AxisLine]) {
        for line in axisLines {
            let scale = line.isX ? x : y
            var place: CGFloat
            if let edge = line.edge {
                place = min(scale.start, scale.end) + scale.bandLength * CGFloat(edge)
            } else if scale.kind == .categories, let index = scale.categories.firstIndex(of: line.at.name) {
                place = min(scale.start, scale.end) + scale.bandLength * (CGFloat(index) + 0.5)
            } else {
                place = scale.place(line.at) ?? 0
            }
            var path = Path()
            var stroke = line.spec.stroke ?? StrokeStyle(lineWidth: 0.5)
            if line.isTick {
                let length = tickLength(line)
                if line.isX {
                    let edge = line.side == .top ? plot.minY : plot.maxY
                    path.move(to: CGPoint(x: plot.minX + place, y: edge))
                    path.addLine(to: CGPoint(x: plot.minX + place, y: edge + (line.side == .top ? -length : length)))
                } else {
                    let edge = line.side == .leading ? plot.minX : plot.maxX
                    path.move(to: CGPoint(x: edge, y: plot.minY + place))
                    let reach = line.side == .leading ? -length : length
                    path.addLine(to: CGPoint(x: edge + reach, y: plot.minY + place))
                }
            } else if line.isX {
                path.move(to: CGPoint(x: plot.minX + place, y: plot.minY))
                path.addLine(to: CGPoint(x: plot.minX + place, y: plot.maxY))
                // Lines at the values of numbers and dates along x are dashed, two points on and two off.
                if line.spec.stroke == nil && scale.kind != .categories {
                    stroke.dash = [2, 2]
                }
            } else {
                path.move(to: CGPoint(x: plot.minX, y: plot.minY + place))
                path.addLine(to: CGPoint(x: plot.maxX, y: plot.minY + place))
            }
            let style = line.look.style ?? AnyShapeStyle(GridInk())
            path = path.offsetBy(dx: line.look.offset.width, dy: line.look.offset.height)
            lines.append(AxisStroke(
                path: path, stroke: stroke, style: style, isX: line.isX,
                snapsToPixel: line.spec.snapsToPixel ?? false, pixelOffset: line.spec.pixelOffset))
        }
    }

    private func tickLength(_ line: AxisLine) -> CGFloat {
        switch line.spec.length.form {
        case .automatic: return 4
        case .label(let extra), .longestLabel(let extra): return 4 + line.labelLength + extra
        case .points(let length): return length
        }
    }
}

/// The size of a label the chart writes itself.
func labelSize(_ text: String) -> CGSize {
    let font = UIFont.preferredFont(forTextStyle: .caption2)
    let size = (text as NSString).size(withAttributes: [.font: font])
    return CGSize(width: size.width, height: font.lineHeight)
}
