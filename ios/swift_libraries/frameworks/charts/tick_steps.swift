// The round steps between axis values: of numbers, and of the calendar.
//
// Used by the scales, the axis marks and the bins.
// Uses Foundation.
//
// Main parts, in order: number steps and their ticks, calendar steps and their ticks, date formats.

import Foundation

/// The round step that cuts a span into a number of parts closest to the wanted one.
///
/// Apple's charts aim at three parts: 0 to 7 gets steps of 2, 0 to 70 of 25, 0 to 108 of 50.
/// Steps of 2.5 are only taken where they stay whole numbers; a tie takes the smaller step.
func niceStep(
    _ span: Double, intervals: Int, low: Double? = nil, whole: Bool = false
) -> Double {
    guard span > 0, span.isFinite else { return 1 }
    let exponent: Double = Swift._log10(span).rounded(.down)
    let magnitude: Double = pow(10.0, exponent)
    var best = magnitude
    var bestDistance = Double.infinity
    for scale in [0.01, 0.1, 1, 10] {
        let base = magnitude * scale
        var factors: [Double] = [1, 2, 5]
        if base >= 10 { factors.insert(2.5, at: 2) }
        for factor in factors {
            let step = factor * base
            if whole, step < 1 { continue }
            let parts: Double
            if let low {
                parts = ((low + span) / step - 1e-9).rounded(.up) - (low / step + 1e-9).rounded(.down)
            } else {
                parts = span / step
            }
            let distance = abs(parts - Double(intervals))
            if distance < bestDistance - 1e-9 {
                best = step
                bestDistance = distance
            }
        }
    }
    return best
}

/// The multiples of a step that lie within a range, ends included.
func stepTicks(_ low: Double, _ high: Double, _ step: Double) -> [Double] {
    guard step > 0, step.isFinite, high >= low else { return [] }
    var index = (low / step - 1e-9).rounded(.up)
    var result: [Double] = []
    while index * step <= high + step * 1e-9, result.count < 1_000 {
        var value = index * step
        // Keep 0.006 from becoming 0.006000000000000001.
        let digits: Double = Swift.min(Swift.max((-Swift._log10(step)).rounded(.up) + 2, 0), 300)
        let shift: Double = pow(10.0, digits)
        let kept = (value * shift).rounded() / shift
        if kept.isFinite { value = kept }
        result.append(value == 0 ? 0 : value)
        index += 1
    }
    return result
}

/// So many of one calendar unit.
struct DateStep: Equatable {
    var unit: Calendar.Component
    var count: Int

    /// About how long one step lasts, which is enough to choose among them.
    var seconds: Double {
        let one: Double
        switch unit {
        case .nanosecond: one = 1e-9
        case .second: one = 1
        case .minute: one = 60
        case .hour: one = 3_600
        case .day, .weekday: one = 86_400
        case .weekOfYear, .weekOfMonth, .weekdayOrdinal: one = 604_800
        case .month: one = 2_629_746
        case .quarter: one = 7_889_238
        case .year, .yearForWeekOfYear: one = 31_556_952
        case .era: one = 3_155_695_200
        default: one = 86_400
        }
        return one * Double(count)
    }

    static let choices: [DateStep] = [
        DateStep(unit: .second, count: 1), DateStep(unit: .second, count: 2), DateStep(unit: .second, count: 5),
        DateStep(unit: .second, count: 10), DateStep(unit: .second, count: 15), DateStep(unit: .second, count: 30),
        DateStep(unit: .minute, count: 1), DateStep(unit: .minute, count: 2), DateStep(unit: .minute, count: 5),
        DateStep(unit: .minute, count: 10), DateStep(unit: .minute, count: 15), DateStep(unit: .minute, count: 30),
        DateStep(unit: .hour, count: 1), DateStep(unit: .hour, count: 2), DateStep(unit: .hour, count: 3),
        DateStep(unit: .hour, count: 6), DateStep(unit: .hour, count: 12), DateStep(unit: .day, count: 1),
        DateStep(unit: .day, count: 2), DateStep(unit: .weekOfYear, count: 1), DateStep(unit: .weekOfYear, count: 2),
        DateStep(unit: .month, count: 1), DateStep(unit: .month, count: 2), DateStep(unit: .month, count: 3),
        DateStep(unit: .month, count: 6), DateStep(unit: .year, count: 1), DateStep(unit: .year, count: 2),
        DateStep(unit: .year, count: 5), DateStep(unit: .year, count: 10), DateStep(unit: .year, count: 20),
        DateStep(unit: .year, count: 50), DateStep(unit: .year, count: 100),
    ]

    /// The step that cuts a time span into a number of parts closest to the wanted one.
    static func nice(_ span: Double, intervals: Int) -> DateStep {
        var best = choices[0]
        var bestDistance = Double.infinity
        for step in choices {
            let distance = abs(span / step.seconds - Double(intervals))
            if distance < bestDistance - 1e-9 {
                best = step
                bestDistance = distance
            }
        }
        return best
    }

    /// The boundary of this step's unit at or before a date, where the counting starts.
    func anchor(_ date: Date, _ calendar: Calendar) -> Date {
        let whole: Calendar.Component = unit == .quarter ? .month : unit
        return calendar.dateInterval(of: whole, for: date)?.start ?? date
    }

    func after(_ date: Date, _ calendar: Calendar) -> Date? {
        if unit == .quarter {
            let (months, tooMany) = count.multipliedReportingOverflow(by: 3)
            return tooMany ? nil : calendar.date(byAdding: .month, value: months, to: date)
        }
        return calendar.date(byAdding: unit, value: count, to: date)
    }

    /// The boundaries within a range.
    func ticks(_ low: Date, _ high: Date, _ calendar: Calendar) -> [Date] {
        var current = anchor(low, calendar)
        var result: [Date] = []
        var guardCount = 0
        while current <= high, result.count < 1_000, guardCount < 100_000 {
            if current >= low { result.append(current) }
            guard let next = after(current, calendar), next > current else { break }
            current = next
            guardCount += 1
        }
        return result
    }

    /// The pieces of a date that an axis names at this step.
    var template: String {
        switch unit {
        case .nanosecond, .second: return "jmmss"
        case .minute: return "jmm"
        case .hour: return "j"
        case .day, .weekday, .weekOfYear, .weekOfMonth, .weekdayOrdinal: return "MMMd"
        case .month, .quarter: return "MMM"
        default: return "y"
        }
    }

    func name(_ date: Date, _ calendar: Calendar) -> String {
        let formatter = DateFormatter()
        formatter.calendar = calendar
        formatter.timeZone = calendar.timeZone
        formatter.locale = calendar.locale ?? Locale.current
        formatter.setLocalizedDateFormatFromTemplate(template)
        return formatter.string(from: date)
    }
}
