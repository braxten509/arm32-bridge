// The scale of one axis: its domain, found in the data or given, and where each value stands in points.
//
// Used by the layout, the mark geometry and the chart proxy.
// Uses the steps of tick_steps.swift and the settings of chart_settings.swift.
//
// Main parts, in order: the facts of an axis, making the domain, places and values, ticks.

import Foundation
import SwiftUI

/// What the data and the marks say about one axis.
struct AxisFacts {
    var values: [PlotValue] = []
    var isWhole = true
    /// Whether the axis measures amounts, which start at zero and end at round numbers.
    var measures = false
    var unit: Calendar.Component?
    var calendar: Calendar?
    var label: Text?

    mutating func add(_ channel: Channel) {
        values.append(channel.value)
        if let top = channel.top { values.append(top) }
        isWhole = isWhole && channel.isWhole
        label = label ?? channel.label
        calendar = calendar ?? channel.calendar
        guard let part = channel.unit, case .date(let date) = channel.value else { return }
        unit = part
        let whole = (calendar ?? .current).dateInterval(of: part, for: date)
        if let whole {
            values.append(.date(whole.start))
            values.append(.date(whole.end))
        }
    }

    mutating func add(number: Double) {
        values.append(.number(number))
    }
}

struct PlaceScale {
    enum Kind { case empty, numbers, dates, categories }

    var kind = Kind.empty
    var form = ScaleType.Form.linear
    var low = 0.0
    var high = 0.0
    var categories: [String] = []
    /// The places of the low end and of the high end, or of the first and last category's outer edges.
    var start: CGFloat = 0
    var end: CGFloat = 0
    var isWhole = false
    var calendar = Calendar.current
    var unit: Calendar.Component?
    var label: Text?
    /// Room at the top of each category's band, where its name is written.
    var bandInset: CGFloat = 0
    var isReversed = false
    /// How many screens long a scrolled axis is; automatic marks are as close on each.
    var density: CGFloat = 1

    init() {}

    /// - Parameter isMarked: whether the axis has marks; a hidden one ends its amounts where the data does.
    init(_ facts: AxisFacts, _ setting: PlaceScaleSetting, isMarked: Bool = true) {
        var values = facts.values
        let domain = setting.domain
        domain?.modify?(&values)
        let given = domain?.values
        label = facts.label
        calendar = facts.calendar ?? .current
        unit = facts.unit
        isWhole = facts.isWhole
        form = setting.type?.form ?? .linear

        let all = values + (given ?? [])
        let hasCategory = all.contains { if case .category = $0 { return true } else { return false } }
        let hasDate = all.contains { if case .date = $0 { return true } else { return false } }
        if hasCategory || form == .category {
            kind = .categories
            var seen = Set<String>()
            categories = (given ?? values).map(\.name).filter { seen.insert($0).inserted }
        } else if !all.isEmpty {
            kind = hasDate || form == .date ? .dates : .numbers
            find(values.compactMap(\.number), given?.compactMap(\.number), domain, facts.measures, isMarked)
        }
        if domain?.reversed == true { categories.reverse() }
        isReversed = domain?.reversed == true
    }

    private mutating func find(
        _ data: [Double], _ given: [Double]?, _ domain: _ScaleDomainOutputs?, _ measures: Bool, _ isMarked: Bool
    ) {
        if let given, let first = given.min(), let last = given.max() {
            low = first
            high = last
            return
        }
        let finite = data.filter { $0.isFinite }
        var lowest = finite.min() ?? 0
        var highest = finite.max() ?? 0
        if kind == .dates {
            low = lowest
            high = highest
            return
        }
        if form == .log {
            let positive = finite.filter { $0 > 0 }
            let smallest: Double = positive.min() ?? 1
            let largest: Double = positive.max() ?? 10
            let bottom: Double = Swift._log10(smallest).rounded(.down)
            let top: Double = (Swift._log10(largest) - 1e-9).rounded(.up)
            low = pow(10.0, bottom)
            high = pow(10.0, top)
            if high <= low { high = low * 10 }
            return
        }
        let includesZero = domain?.includesZero ?? measures
        if includesZero {
            lowest = min(lowest, 0)
            highest = max(highest, 0)
        }
        low = lowest
        high = highest
        // Every axis of numbers ends at round ones, but a hidden one of amounts ends at the data's own.
        guard highest > lowest, isMarked || !includesZero else { return }
        let step = niceStep(highest - lowest, intervals: 3, low: lowest, whole: false)
        low = (lowest / step + 1e-9).rounded(.down) * step
        high = (highest / step - 1e-9).rounded(.up) * step
    }

    private func bent(_ value: Double) -> Double {
        switch form {
        case .log: return Swift._log10(max(value, .leastNonzeroMagnitude))
        case .power(let exponent): return value < 0 ? -pow(-value, exponent) : pow(value, exponent)
        case .symmetricLog(let slope):
            let size = log1p(abs(value) * slope)
            return value < 0 ? -size : size
        default: return value
        }
    }

    private func unbent(_ value: Double) -> Double {
        switch form {
        case .log: return pow(10, value)
        case .power(let exponent): return value < 0 ? -pow(-value, 1 / exponent) : pow(value, 1 / exponent)
        case .symmetricLog(let slope):
            let size = expm1(abs(value)) / slope
            return value < 0 ? -size : size
        default: return value
        }
    }

    private var from: CGFloat { isReversed && kind != .categories ? end : start }
    private var to: CGFloat { isReversed && kind != .categories ? start : end }

    func place(number: Double) -> CGFloat {
        let first = bent(low), last = bent(high)
        // A single value of a position axis stands in the middle, of an amount axis at its start.
        guard last != first else { return low == 0 ? from : (from + to) / 2 }
        return from + (to - from) * CGFloat((bent(number) - first) / (last - first))
    }

    var bandLength: CGFloat {
        return categories.isEmpty ? 0 : abs(end - start) / CGFloat(categories.count)
    }

    /// The stretch of the axis a category has for its marks.
    func band(_ name: String) -> (low: CGFloat, length: CGFloat)? {
        guard let index = categories.firstIndex(of: name) else { return nil }
        let length = bandLength
        return (min(start, end) + length * CGFloat(index) + bandInset, max(length - bandInset, 0))
    }

    func place(_ value: PlotValue) -> CGFloat? {
        if kind == .categories {
            return band(value.name).map { $0.low + $0.length / 2 }
        }
        return value.number.map { place(number: $0) }
    }

    func value(at position: CGFloat) -> PlotValue? {
        switch kind {
        case .empty: return nil
        case .categories:
            guard bandLength > 0 else { return nil }
            // Tested before the change to a whole number, which an endless position would not survive.
            let band = ((position - min(start, end)) / bandLength).rounded(.down)
            guard band >= 0, band < CGFloat(categories.count) else { return nil }
            return .category(categories[Int(band)])
        case .numbers, .dates:
            guard to != from else { return nil }
            let first = bent(low), last = bent(high)
            let number = unbent(first + (last - first) * Double((position - from) / (to - from)))
            return kind == .dates ? .date(Date(timeIntervalSinceReferenceDate: number)) : .number(number)
        }
    }

    /// The values the axis is marked at, and for dates the step between them.
    func ticks(_ rule: AxisMarkValues) -> (values: [PlotValue], step: DateStep?) {
        if case .these(let values) = rule.rule { return (values, dateStep(rule)) }
        switch kind {
        case .empty: return ([], nil)
        case .categories: return (categories.map { .category($0) }, nil)
        case .dates:
            let step = dateStep(rule)!
            let first = Date(timeIntervalSinceReferenceDate: low)
            let last = Date(timeIntervalSinceReferenceDate: high)
            var used = calendar
            if case .every(_, let chosen) = rule.rule { used = chosen ?? calendar }
            return (step.ticks(first, last, used).map { .date($0) }, step)
        case .numbers:
            return (numberTicks(rule).map { .number($0) }, nil)
        }
    }

    private func dateStep(_ rule: AxisMarkValues) -> DateStep? {
        guard kind == .dates else { return nil }
        if case .every(let step, _) = rule.rule { return step }
        var wanted: Int?
        if case .automatic(let count, _) = rule.rule { wanted = count }
        return DateStep.nice(high - low, intervals: intervalCount(wanted, otherwise: 4))
    }

    /// How many steps an axis is cut into: one less than the ticks asked for, within what can be drawn.
    private func intervalCount(_ ticks: Int?, otherwise usual: Int) -> Int {
        let base = ticks.map { Swift.min(Swift.max($0, 2), 1_001) - 1 } ?? usual
        let scaled = (CGFloat(base) * density).rounded()
        return scaled >= 1 ? Int(Swift.min(scaled, 1_000)) : 1
    }

    private func numberTicks(_ rule: AxisMarkValues) -> [Double] {
        guard high > low else { return [] }
        if case .stride(let step) = rule.rule { return stepTicks(low, high, step) }
        if form == .log {
            var values: [Double] = []
            let first: Double = (Swift._log10(low) - 1e-9).rounded(.up)
            var value: Double = pow(10.0, first)
            while value <= high * (1 + 1e-9), values.count < 100 {
                values.append(value)
                value *= 10
            }
            return values
        }
        var wanted: Int?
        var smallest = 0.0
        if case .automatic(let count, let minimum) = rule.rule {
            wanted = count
            smallest = minimum ?? 0
        }
        let intervals = intervalCount(wanted, otherwise: 3)
        let step = max(niceStep(high - low, intervals: intervals, low: low, whole: isWhole), smallest)
        return stepTicks(low, high, step)
    }

    func name(_ value: PlotValue, step: DateStep?) -> String {
        if case .date(let date) = value {
            return (step ?? DateStep(unit: unit ?? .day, count: 1)).name(date, calendar)
        }
        return value.name
    }
}
