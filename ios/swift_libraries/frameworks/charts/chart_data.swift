// Gets the marks ready before anything is placed.
//
// Computes plotted functions, finds which way bars run, piles up stacks and gathers what each axis shows.
//
// Used by the layout of chart_layout.swift.
// Uses MarkRecord, FunctionPlot and the scales of place_scale.swift.
//
// Main parts, in order: the prepared mark, functions, direction, stacking, the facts of the axes.

import Foundation
import SwiftUI

struct PreparedMark {
    var record: MarkRecord
    /// Whether the mark's amount runs from left to right.
    var isHorizontal = false
    /// The two ends of a stacked mark, in the values of the amount axis.
    var stacked: (base: Double, top: Double)?
    /// Keeps the points of a function in the order they were computed.
    var isOrdered = false
    var order: Int
}

struct ChartData {
    var marks: [PreparedMark] = []
    var x = AxisFacts()
    var y = AxisFacts()
    /// The values of `position(by:)`, in the order they appear.
    var groups: [PlotValue] = []
    var isHorizontal = false

    var isPolar: Bool { !marks.isEmpty && marks.allSatisfy { $0.record.kind == .sector } }

    init(_ records: [MarkRecord], _ settings: ChartSettings, samples: Int) {
        var expanded: [(record: MarkRecord, isOrdered: Bool)] = []
        for (index, record) in records.enumerated() {
            if let function = record.function {
                let points = sampled(function, record, series: index, among: records, settings, samples)
                expanded += points.map { ($0, true) }
            } else {
                expanded.append((record, false))
            }
        }
        marks = expanded.enumerated().map { index, entry in
            PreparedMark(record: entry.record, isOrdered: entry.isOrdered, order: index)
        }
        for index in marks.indices { marks[index].isHorizontal = runsAcross(marks[index].record) }
        isHorizontal = marks.contains { $0.isHorizontal }
        stack()
        gather()
    }

    /// Bars and areas run across when their amounts are on the x axis.
    private func runsAcross(_ record: MarkRecord) -> Bool {
        guard record.kind == .bar || record.kind == .area else { return false }
        func isNumber(_ channel: Channel?) -> Bool {
            if case .number = channel?.value { return true }
            return false
        }
        let xAmount = isNumber(record.x.first) && record.x.first?.unit == nil
        let yAmount = isNumber(record.y.first) && record.y.first?.unit == nil
        if record.kind == .area {
            if record.x.start != nil && record.y.middle != nil { return true }
            return xAmount && !yAmount && record.y.middle != nil
        }
        if xAmount && !yAmount { return record.y.first != nil || record.x.middle != nil }
        return false
    }

    private mutating func stack() {
        var positive: [[AnyHashable]: Double] = [:]
        var negative: [[AnyHashable]: Double] = [:]
        var totals: [[AnyHashable]: Double] = [:]
        var keys: [Int: ([AnyHashable], Double)] = [:]
        for (index, mark) in marks.enumerated() {
            let record = mark.record
            guard record.kind == .bar || record.kind == .area else { continue }
            let amount = mark.isHorizontal ? record.x : record.y
            let place = mark.isHorizontal ? record.y : record.x
            guard let channel = amount.middle, case .number(let value) = channel.value else { continue }
            var key: [AnyHashable] = [record.kind == .bar]
            if let spot = place.middle {
                if let unit = spot.unit, case .date(let date) = spot.value {
                    let calendar = spot.calendar ?? .current
                    key.append(calendar.dateInterval(of: unit, for: date)?.start ?? date)
                } else {
                    key.append(spot.value)
                }
            }
            if let group = record.positionBy?.value { key.append(group) }
            keys[index] = (key, value)
            totals[key, default: 0] += abs(value)
        }
        for index in keys.keys.sorted() {
            guard let (key, value) = keys[index] else { continue }
            let method = marks[index].record.stacking.storage
            if method == .unstacked {
                marks[index].stacked = (0, value)
                continue
            }
            let scale = method == .normalized ? (totals[key].map { $0 == 0 ? 1 : 1 / $0 } ?? 1) : 1
            var base: Double
            if method == .center {
                base = positive[key] ?? -(totals[key] ?? 0) / 2
                positive[key] = base + abs(value)
                marks[index].stacked = (base, base + abs(value))
                continue
            }
            if value >= 0 {
                base = positive[key] ?? 0
                positive[key] = base + value
            } else {
                base = negative[key] ?? 0
                negative[key] = base + value
            }
            marks[index].stacked = (base * scale, (base + value) * scale)
        }
    }

    private mutating func gather() {
        for mark in marks {
            let record = mark.record
            if let group = record.positionBy?.value, !groups.contains(group) { groups.append(group) }
            guard record.kind != .sector else { continue }
            for isX in [true, false] {
                var facts = isX ? x : y
                let spread = isX ? record.x : record.y
                if let stacked = mark.stacked, isX == mark.isHorizontal {
                    facts.add(number: stacked.base)
                    facts.add(number: stacked.top)
                    facts.isWhole = facts.isWhole && (spread.first?.isWhole ?? true)
                        && record.stacking.storage != .normalized
                    facts.label = facts.label ?? spread.first?.label
                } else {
                    for channel in spread.channels { facts.add(channel) }
                }
                if isX { x = facts } else { y = facts }
            }
        }
        // Amounts start at zero and end at round numbers: the y axis unless the chart runs across.
        x.measures = isHorizontal
        y.measures = !isHorizontal
    }
}

/// The marks that stand for a function: its values at even steps across the x axis.
private func sampled(
    _ function: FunctionPlot, _ record: MarkRecord, series: Int, among records: [MarkRecord],
    _ settings: ChartSettings, _ samples: Int
) -> [MarkRecord] {
    let range: ClosedRange<Double>
    let given = settings.x.domain?.values?.compactMap(\.number) ?? []
    let data = records.flatMap { $0.x.channels }.compactMap(\.value.number)
    if let domain = function.domain {
        range = domain
    } else if let low = given.min(), let high = given.max(), high > low {
        range = low...high
    } else if let low = data.min(), let high = data.max(), high > low {
        range = low...high
    } else {
        range = -10...10
    }
    let count = max(samples, 2)
    var made: [MarkRecord] = []
    for step in 0...count {
        let input = range.lowerBound + (range.upperBound - range.lowerBound) * Double(step) / Double(count)
        var mark = record
        mark.function = nil
        mark.series = .category("function \(series)")
        func channel(_ label: Text, _ value: Double) -> Channel {
            return Channel(label: label, value: .number(value))
        }
        switch function.form {
        case .value(let of):
            let output = of(input)
            guard output.isFinite else { continue }
            mark.x = Spread(channel(function.xLabel, input))
            mark.y = Spread(channel(function.yLabel, output))
        case .band(let of):
            let output = of(input)
            guard output.yStart.isFinite, output.yEnd.isFinite else { continue }
            mark.x = Spread(channel(function.xLabel, input))
            mark.y = Spread(channel(function.yLabel, output.yStart), channel(function.yLabel, output.yEnd))
        case .path(let of):
            let output = of(input)
            guard output.x.isFinite, output.y.isFinite else { continue }
            mark.x = Spread(channel(function.xLabel, output.x))
            mark.y = Spread(channel(function.yLabel, output.y))
        }
        if mark.kind == .area, case .value = function.form { mark.stacking = .unstacked }
        made.append(mark)
    }
    return made
}
