// Turns each mark into a shape in the plot's coordinates: bars, points, rules, rectangles and sectors.
//
// Used by the chart view; lines and areas, which join many marks, are in series_geometry.swift.
// Uses the layout of chart_layout.swift.
//
// Main parts, in order: a drawn mark, extents along an axis, the shapes of the single marks.

import Foundation
import SwiftUI

struct DrawnSymbol {
    var center: CGPoint
    var size: CGSize
    var shape: AnyChartSymbolShape
    var view: AnyView?
}

struct DrawnMark: Identifiable {
    var id: Int
    var path = Path()
    var bounds = CGRect.null
    var stroke: StrokeStyle?
    var style: AnyShapeStyle
    var record: MarkRecord
    var symbol: DrawnSymbol?
    /// Where an annotation laid over the mark goes, when that is not the middle of its bounds.
    var focus: CGPoint?
    var spokenPlace = ""
    var spokenAmount = ""
}

struct MarkGeometry {
    let layout: ChartLayout
    var width: CGFloat { layout.plot.width }
    var height: CGFloat { layout.plot.height }

    init(_ layout: ChartLayout) { self.layout = layout }

    /// How far apart the nearest two values of a numeric axis stand, which `ratio` sizes are parts of.
    private func spacing(_ scale: PlaceScale, isX: Bool) -> CGFloat? {
        let values = layout.data.marks.compactMap { (isX ? $0.record.x : $0.record.y).middle?.value.number }
        let places = Set(values).map { scale.place(number: $0) }.sorted()
        return zip(places, places.dropFirst()).map { $1 - $0 }.min()
    }

    private func sized(_ size: MarkDimension, within room: CGFloat?, ratio: CGFloat) -> CGFloat {
        switch size.storage {
        case .automatic: return room.map { $0 * ratio } ?? 8
        case .fixed(let value): return value
        case .ratio(let value): return value * (room ?? 8)
        case .inset(let value): return max((room ?? 8) - 2 * value, 0)
        }
    }

    /// The stretch a mark covers along one axis; nil when its value has no place on the scale.
    func extent(
        _ mark: PreparedMark, isX: Bool, size: MarkDimension, ratio: CGFloat = 0.7
    ) -> (CGFloat, CGFloat)? {
        let record = mark.record
        let scale = isX ? layout.x : layout.y
        let spread = isX ? record.x : record.y
        let length = isX ? width : height
        let offsets = record.offsets
        let start = isX ? offsets.xStart : offsets.yStart, end = isX ? offsets.xEnd : offsets.yEnd

        if let stacked = mark.stacked, isX == mark.isHorizontal {
            return (scale.place(number: stacked.base) + start, scale.place(number: stacked.top) + end)
        }
        if let from = spread.start, let to = spread.end {
            guard var first = scale.place(from.value), var last = scale.place(to.value) else { return nil }
            if scale.kind == .categories, let low = scale.band(from.value.name), let high = scale.band(to.value.name) {
                first = low.low
                last = high.low + high.length
            }
            return (first + start, last + end)
        }
        if let channel = spread.middle {
            var center: CGFloat
            var room: CGFloat?
            if scale.kind == .categories {
                guard let band = scale.band(channel.value.name) else { return nil }
                center = band.low + band.length / 2
                room = band.length
            } else if let unit = channel.unit, case .date(let date) = channel.value,
                      let whole = (channel.calendar ?? .current).dateInterval(of: unit, for: date) {
                let low = scale.place(number: whole.start.timeIntervalSinceReferenceDate)
                let high = scale.place(number: whole.end.timeIntervalSinceReferenceDate)
                center = (low + high) / 2
                room = abs(high - low)
            } else {
                guard let place = scale.place(channel.value) else { return nil }
                center = place
                if case .ratio = size.storage { room = spacing(scale, isX: isX) }
                if case .inset = size.storage { room = spacing(scale, isX: isX) }
            }
            // Marks that `position(by:)` sets apart share the room of their place.
            var part = ratio
            let groups = layout.data.groups
            let along = record.positionAxis.map { $0 == (isX ? Axis.horizontal : .vertical) }
                ?? (isX != mark.isHorizontal)
            if along, let group = record.positionBy?.value, groups.count > 1,
               let index = groups.firstIndex(of: group), let whole = room {
                let span = sized(record.positionSpan, within: whole, ratio: 0.7)
                let share = span / CGFloat(groups.count)
                center += -span / 2 + share * (CGFloat(index) + 0.5)
                room = share
                part = 0.7
            }
            let measure = sized(size, within: room, ratio: part)
            return (center - measure / 2 + start, center + measure / 2 + end)
        }
        let first = spread.startPoints ?? 0, last = spread.endPoints ?? length
        return (first + start, last + end)
    }

    /// The middle of a mark along an axis; marks without a value there stand in the middle of the plot.
    func middle(_ mark: PreparedMark, isX: Bool) -> CGFloat? {
        let record = mark.record
        let spread = isX ? record.x : record.y
        let length = isX ? width : height
        let offset = isX ? record.offsets.xStart : record.offsets.yStart
        if let stacked = mark.stacked, isX == mark.isHorizontal {
            return (isX ? layout.x : layout.y).place(number: stacked.top) + offset
        }
        if spread.middle != nil {
            return extent(mark, isX: isX, size: .automatic).map { ($0.0 + $0.1) / 2 }
        }
        if let range = spread.start, let other = spread.end {
            let scale = isX ? layout.x : layout.y
            guard let low = scale.place(range.value), let high = scale.place(other.value) else { return nil }
            return (low + high) / 2 + offset
        }
        return (spread.startPoints ?? length / 2) + offset
    }

    func style(of record: MarkRecord) -> AnyShapeStyle {
        if let value = record.styleBy?.value { return layout.looks.style(for: value) }
        return record.style ?? AnyShapeStyle(TintShapeStyle())
    }

    func symbol(of record: MarkRecord, at center: CGPoint) -> DrawnSymbol {
        var size = record.symbolSize ?? CGSize(width: 8, height: 8)
        if let value = record.symbolSizeBy?.value { size = squareOfArea(layout.looks.area(for: value)) }
        var shape = record.symbolShape ?? AnyChartSymbolShape(BasicChartSymbolShape.circle)
        if let value = record.symbolBy?.value { shape = layout.looks.symbolShape(for: value) }
        return DrawnSymbol(center: center, size: size, shape: shape, view: record.symbolView?())
    }

    /// The words that stand for a mark when it is read aloud.
    func spoken(_ mark: inout DrawnMark) {
        let record = mark.record
        func words(_ spread: Spread, _ scale: PlaceScale) -> String {
            return spread.channels.map { scale.name($0.value, step: nil) }.joined(separator: " to ")
        }
        mark.spokenPlace = words(record.x, layout.x)
        mark.spokenAmount = words(record.y, layout.y)
        if record.kind == .sector {
            mark.spokenPlace = record.styleBy?.value.name ?? ""
            mark.spokenAmount = record.angle?.value.name ?? ""
        }
    }

    /// A bar with the two ends of its amount on whole pixels, as Apple draws it, inside the plot as it shows.
    private func wholeEnds(_ rect: CGRect, sideways: Bool) -> CGRect {
        let origin = sideways ? layout.plot.minX : layout.plot.minY
        let full = sideways ? width : height
        let shown = sideways ? layout.shownPlot.width : layout.shownPlot.height
        func snapped(_ end: CGFloat) -> CGFloat {
            let whole = ((origin + end) * layout.pixels).rounded() / layout.pixels - origin
            return end <= full + 1e-6 ? min(whole, shown) : whole
        }
        if sideways {
            let left = snapped(rect.minX)
            return CGRect(x: left, y: rect.minY, width: snapped(rect.maxX) - left, height: rect.height)
        }
        let top = snapped(rect.minY)
        return CGRect(x: rect.minX, y: top, width: rect.width, height: snapped(rect.maxY) - top)
    }

    private func shape(of mark: PreparedMark, _ drawn: inout DrawnMark) -> Bool {
        let record = mark.record
        switch record.kind {
        case .bar, .rectangle:
            var prepared = mark
            // Marks of a mask are not stacked; their amounts start at zero.
            let amount = mark.isHorizontal ? record.x : record.y
            if record.kind == .bar, prepared.stacked == nil, case .number(let value) = amount.middle?.value {
                prepared.stacked = (0, value)
            }
            guard let across = extent(prepared, isX: true, size: record.width),
                  let down = extent(prepared, isX: false, size: record.height) else { return false }
            var rect = CGRect(x: min(across.0, across.1), y: min(down.0, down.1),
                              width: abs(across.1 - across.0), height: abs(down.1 - down.0))
            if record.kind == .bar { rect = wholeEnds(rect, sideways: mark.isHorizontal) }
            if let radius = record.cornerRadius, radius > 0 {
                drawn.path = Path(roundedRect: rect, cornerRadius: radius, style: record.cornerStyle)
            } else {
                drawn.path = Path(rect)
            }
            drawn.bounds = rect
        case .point:
            guard let x = middle(mark, isX: true), let y = middle(mark, isX: false) else { return false }
            let symbol = symbol(of: record, at: CGPoint(x: x, y: y))
            drawn.symbol = symbol
            drawn.bounds = CGRect(x: x - symbol.size.width / 2, y: y - symbol.size.height / 2,
                                  width: symbol.size.width, height: symbol.size.height)
            drawn.path = symbolPath(symbol)
        case .rule:
            let flat = record.y.middle != nil && record.x.middle == nil
            var from: CGPoint, to: CGPoint
            if flat {
                guard let y = middle(mark, isX: false), let across = extent(mark, isX: true, size: .automatic)
                else { return false }
                (from, to) = (CGPoint(x: across.0, y: y), CGPoint(x: across.1, y: y))
            } else {
                guard let x = middle(mark, isX: true), let down = extent(mark, isX: false, size: .automatic)
                else { return false }
                (from, to) = (CGPoint(x: x, y: down.0), CGPoint(x: x, y: down.1))
            }
            drawn.path.move(to: from)
            drawn.path.addLine(to: to)
            drawn.stroke = ruleStroke(record)
            drawn.bounds = CGRect(x: min(from.x, to.x), y: min(from.y, to.y),
                                  width: abs(to.x - from.x), height: abs(to.y - from.y))
        case .line, .area, .sector:
            return false
        }
        return true
    }

    private func ruleStroke(_ record: MarkRecord) -> StrokeStyle {
        if let style = record.lineStyle { return style }
        if let value = record.lineStyleBy?.value { return layout.looks.dashing(for: value) }
        return StrokeStyle(lineWidth: 2)
    }

    func symbolPath(_ symbol: DrawnSymbol) -> Path {
        let unit = symbol.shape.perceptualUnitRect
        let origin = CGPoint(x: symbol.center.x - symbol.size.width / 2, y: symbol.center.y - symbol.size.height / 2)
        return symbol.shape.path(in: CGRect(
            x: origin.x + unit.minX * symbol.size.width, y: origin.y + unit.minY * symbol.size.height,
            width: unit.width * symbol.size.width, height: unit.height * symbol.size.height))
    }

    /// The radius a sector mark's dimension names, out of the circle that fits the plot.
    private func radius(_ size: MarkDimension, whole: CGFloat, automatic: CGFloat) -> CGFloat {
        switch size.storage {
        case .automatic: return automatic
        case .fixed(let value): return value
        case .ratio(let value): return value * whole
        case .inset(let value): return max(whole - value, 0)
        }
    }

    private func sectors(_ marks: [PreparedMark]) -> [DrawnMark] {
        let amounts = marks.map { abs($0.record.angle?.value.number ?? 0) }
        let total = amounts.reduce(0, +)
        guard total > 0 else { return [] }
        let whole = min(width, height) / 2
        let center = CGPoint(x: width / 2, y: height / 2)
        var turned: CGFloat = 0
        return zip(marks, amounts).map { mark, amount in
            let record = mark.record
            let from = turned
            turned += CGFloat(amount / total) * 2 * .pi
            let outer = radius(record.outerRadius, whole: whole, automatic: whole)
            let inner = radius(record.innerRadius, whole: whole, automatic: 0)
            var drawn = DrawnMark(id: mark.order, style: style(of: record), record: record)
            drawn.path = sectorPath(
                center: center, inner: inner, outer: outer, from: from, to: turned,
                inset: record.angularInset ?? 0, corner: record.cornerRadius ?? 0,
                roundsTip: record.roundsInnerVertex)
            drawn.bounds = drawn.path.boundingRect
            // A label over a sector sits the golden part of the way from the hole to the rim.
            let middle = (from + turned) / 2, reach = inner + (outer - inner) * 0.618
            drawn.focus = CGPoint(x: center.x + reach * sin(middle), y: center.y - reach * cos(middle))
            spoken(&drawn)
            return drawn
        }
    }

    /// All marks as they are drawn, in the order they are drawn.
    func drawn() -> [DrawnMark] {
        var result = sectors(layout.data.marks.filter { $0.record.kind == .sector })
        for mark in layout.data.marks {
            var drawn = DrawnMark(id: mark.order, style: style(of: mark.record), record: mark.record)
            guard shape(of: mark, &drawn) else { continue }
            spoken(&drawn)
            result.append(drawn)
        }
        result += joined(layout.data.marks.filter { $0.record.kind == .line || $0.record.kind == .area })
        // Higher ones are drawn later; marks of one height keep the program's order.
        return result.sorted {
            let first = $0.record.zIndex ?? 0, second = $1.record.zIndex ?? 0
            return first == second ? $0.id < $1.id : first < second
        }
    }

    /// The shape of all of a mark's masks together.
    func mask(of record: MarkRecord) -> Path? {
        guard !record.masks.isEmpty else { return nil }
        var whole = Path()
        for (index, shaping) in record.masks.enumerated() {
            var drawn = DrawnMark(id: index, style: style(of: shaping), record: shaping)
            let prepared = PreparedMark(record: shaping, order: index)
            guard shape(of: prepared, &drawn) else { continue }
            whole.addPath(drawn.stroke.map { drawn.path.strokedPath($0) } ?? drawn.path)
        }
        return whole
    }
}
