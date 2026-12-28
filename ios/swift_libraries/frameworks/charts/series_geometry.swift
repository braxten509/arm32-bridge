// Joins the line and area marks of each series into one shape.
//
// Used by the mark geometry.
// Uses the interpolation of interpolation.swift.
//
// Main parts, in order: what tells series apart, the runs of lines and areas, symbols on their points.

import Foundation
import SwiftUI

private struct SeriesKey: Hashable {
    var kind: Bool
    var series: PlotValue?
    var style: PlotValue?
    var symbol: PlotValue?
    var dashing: PlotValue?
    var group: PlotValue?
    var layer: UUID?

    init(_ record: MarkRecord) {
        kind = record.kind == .area
        series = record.series
        style = record.styleBy?.value
        symbol = record.symbolBy?.value
        dashing = record.lineStyleBy?.value
        group = record.positionBy?.value
        layer = record.composite?.id
    }
}

extension MarkGeometry {
    func joined(_ marks: [PreparedMark]) -> [DrawnMark] {
        var order: [SeriesKey] = []
        var series: [SeriesKey: [PreparedMark]] = [:]
        for mark in marks {
            let key = SeriesKey(mark.record)
            if series[key] == nil { order.append(key) }
            series[key, default: []].append(mark)
        }
        var result: [DrawnMark] = []
        for key in order {
            guard let members = series[key], let first = members.first else { continue }
            result += key.kind ? [area(members, first)].compactMap { $0 } : line(members, first)
        }
        return result
    }

    private func line(_ members: [PreparedMark], _ first: PreparedMark) -> [DrawnMark] {
        var points: [(point: CGPoint, mark: PreparedMark)] = []
        for mark in members {
            guard let x = middle(mark, isX: true), let y = middle(mark, isX: false) else { continue }
            points.append((CGPoint(x: x, y: y), mark))
        }
        if !first.isOrdered { points = sortedAlong(points, across: false) }
        let record = first.record
        var drawn = DrawnMark(id: first.order, style: style(of: record), record: record)
        addRun(points.map(\.point), to: &drawn.path, record.interpolation, across: false, starts: true)
        if let value = record.lineStyleBy?.value {
            drawn.stroke = layout.looks.dashing(for: value)
        } else {
            drawn.stroke = record.lineStyle ?? StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round)
        }
        drawn.bounds = drawn.path.boundingRect
        drawn.record.annotations = []
        spoken(&drawn)
        var result = [drawn]
        // Symbols and annotations belong to the single points.
        for (point, mark) in points where mark.record.hasSymbol || !mark.record.annotations.isEmpty {
            var spot = DrawnMark(id: mark.order, style: style(of: mark.record), record: mark.record)
            spot.bounds = CGRect(origin: point, size: .zero)
            if mark.record.hasSymbol {
                let symbol = symbol(of: mark.record, at: point)
                spot.symbol = symbol
                spot.path = symbolPath(symbol)
                spot.bounds = spot.path.boundingRect
            }
            spoken(&spot)
            result.append(spot)
        }
        return result
    }

    private func sortedAlong(
        _ points: [(point: CGPoint, mark: PreparedMark)], across: Bool
    ) -> [(point: CGPoint, mark: PreparedMark)] {
        return points.enumerated().sorted { one, two in
            let first = across ? one.element.point.y : one.element.point.x
            let second = across ? two.element.point.y : two.element.point.x
            return first == second ? one.offset < two.offset : first < second
        }.map(\.element)
    }

    private func area(_ members: [PreparedMark], _ first: PreparedMark) -> DrawnMark? {
        let across = first.isHorizontal
        var edges: [(top: CGPoint, base: CGPoint)] = []
        for mark in members {
            // The position along the area, and the two ends of its amount there.
            guard let place = middle(mark, isX: !across),
                  let amount = extent(mark, isX: across, size: .automatic) else { continue }
            if across {
                edges.append((CGPoint(x: amount.1, y: place), CGPoint(x: amount.0, y: place)))
            } else {
                edges.append((CGPoint(x: place, y: amount.1), CGPoint(x: place, y: amount.0)))
            }
        }
        guard !edges.isEmpty else { return nil }
        if !first.isOrdered { edges.sort { across ? $0.top.y < $1.top.y : $0.top.x < $1.top.x } }
        let record = first.record
        var drawn = DrawnMark(id: first.order, style: style(of: record), record: record)
        addRun(edges.map(\.top), to: &drawn.path, record.interpolation, across: across, starts: true)
        // Stepped edges run back the same way they went.
        var back = record.interpolation
        if case .step(let transition) = back?.storage { back = InterpolationMethod(.step(transition: 1 - transition)) }
        addRun(edges.reversed().map(\.base), to: &drawn.path, back, across: across, starts: false)
        drawn.path.closeSubpath()
        drawn.bounds = drawn.path.boundingRect
        spoken(&drawn)
        return drawn
    }
}
