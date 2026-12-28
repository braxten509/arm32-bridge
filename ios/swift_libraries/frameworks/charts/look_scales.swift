// Which colour, symbol, dashing and symbol size each value of the data gets.
//
// Used by the mark geometry, the legend and the chart proxy.
// Uses the settings of chart_settings.swift.
//
// Main parts, in order: the looks charts give on their own, one look scale, all four together.

import Foundation
import SwiftUI

/// What charts give series when the program says nothing.
enum DefaultLooks {
    static let colors: [Color] = [.blue, .green, .orange, .purple, .red, .teal, .yellow]
    static let symbols: [BasicChartSymbolShape] = [
        .circle, .square, .triangle, .plus, .diamond, .pentagon, .cross, .asterisk,
    ]
    static let lineStyles: [StrokeStyle] = [[], [6, 4], [2, 3], [8, 3, 2, 3]].map {
        StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round, dash: $0.map { CGFloat($0) })
    }
}

/// The colour a type erased style holds, when it is a plain colour.
func plainColor(_ style: AnyShapeStyle) -> Color? {
    // AnyShapeStyle keeps what it was made of to itself; only a description of it tells.
    return Mirror(reflecting: style).descendant("storage", "box", "value") as? Color
}

/// The values one kind of look runs over, with what each gets.
struct LookScale<Look> {
    var values: [PlotValue] = []
    var numbers: ClosedRange<Double>?
    var isGiven = false

    var isEmpty: Bool { values.isEmpty && numbers == nil }

    mutating func add(_ value: PlotValue) {
        guard !isGiven else { return }
        if case .number(let number) = value {
            // A number that is none, or endless, says nothing about where the values lie.
            guard number.isFinite else { return }
            let now = numbers ?? number...number
            numbers = min(now.lowerBound, number)...max(now.upperBound, number)
        } else if !values.contains(value) {
            values.append(value)
        }
    }

    init(_ setting: LookScaleSetting<Look>) {
        guard var given = setting.domain?.values else { return }
        setting.domain?.modify?(&given)
        let ends = given.compactMap { value -> Double? in
            if case .number(let number) = value, number.isFinite { return number } else { return nil }
        }
        if setting.domain?.isRange == true, ends.count == 2 {
            numbers = Swift.min(ends[0], ends[1])...Swift.max(ends[0], ends[1])
        } else {
            values = given
        }
        isGiven = true
    }

    /// Where a value of a numeric domain lies between its ends, from 0 to 1.
    func share(of value: PlotValue, _ setting: LookScaleSetting<Look>) -> Double? {
        guard case .number(let number) = value, let numbers else { return nil }
        guard numbers.upperBound > numbers.lowerBound else { return 0.5 }
        var low = numbers.lowerBound, high = numbers.upperBound, at = number
        if setting.type?.form == .log, low > 0 {
            let kept: Double = Swift.max(number, low)
            at = Swift._log10(kept)
            low = Swift._log10(low)
            high = Swift._log10(high)
        }
        // Halves, so that a span wider than the largest number does not become endless.
        let share = (at / 2 - low / 2) / (high / 2 - low / 2)
        return share.isNaN ? 0 : Swift.min(Swift.max(share, 0), 1)
    }

    /// The value's place in a list of looks that starts again when it is used up.
    func position(of value: PlotValue) -> Int {
        if let index = values.firstIndex(of: value) { return index }
        // A given list of names may be met by the program's values of another type.
        return values.firstIndex { $0.name == value.name } ?? 0
    }
}

struct LookScales {
    var style: LookScale<AnyShapeStyle>
    var symbol: LookScale<AnyChartSymbolShape>
    var lineStyle: LookScale<StrokeStyle>
    var symbolSize: LookScale<CGFloat>
    var settings: ChartSettings
    /// The colours a numeric style goes through, when the program named them.
    var gradientColors: [Color] = []

    init(_ marks: [MarkRecord], _ settings: ChartSettings) {
        self.settings = settings
        style = LookScale(settings.style)
        symbol = LookScale(settings.symbol)
        lineStyle = LookScale(settings.lineStyle)
        symbolSize = LookScale(settings.symbolSize)
        for mark in marks {
            if let value = mark.styleBy?.value { style.add(value) }
            if let value = mark.symbolBy?.value { symbol.add(value) }
            if let value = mark.lineStyleBy?.value { lineStyle.add(value) }
            if let value = mark.symbolSizeBy?.value { symbolSize.add(value) }
        }
    }

    func style(for value: PlotValue) -> AnyShapeStyle {
        if let chosen = settings.style.mapping?(value) { return chosen }
        let range = settings.style.range
        if let share = style.share(of: value, settings.style) {
            return AnyShapeStyle(gradientColor(share))
        }
        let index = style.position(of: value)
        if let values = range?.values, !values.isEmpty { return values[index % values.count] }
        return AnyShapeStyle(DefaultLooks.colors[index % DefaultLooks.colors.count])
    }

    private func gradientColor(_ share: Double) -> Color {
        var colors = settings.style.range?.values.compactMap { plainColor($0) } ?? []
        if colors.count < 2 {
            let base = colors.first ?? Color.blue
            colors = [base.mix(with: .white, by: 0.8), base]
        }
        let place = share * Double(colors.count - 1)
        let index = min(Int(place), colors.count - 2)
        return colors[index].mix(with: colors[index + 1], by: place - Double(index))
    }

    func symbolShape(for value: PlotValue) -> AnyChartSymbolShape {
        if let chosen = settings.symbol.mapping?(value) { return chosen }
        let index = symbol.position(of: value)
        if let values = settings.symbol.range?.values, !values.isEmpty { return values[index % values.count] }
        return AnyChartSymbolShape(DefaultLooks.symbols[index % DefaultLooks.symbols.count])
    }

    func dashing(for value: PlotValue) -> StrokeStyle {
        if let chosen = settings.lineStyle.mapping?(value) { return chosen }
        let index = lineStyle.position(of: value)
        if let values = settings.lineStyle.range?.values, !values.isEmpty { return values[index % values.count] }
        return DefaultLooks.lineStyles[index % DefaultLooks.lineStyles.count]
    }

    /// The area of a symbol, in square points.
    func area(for value: PlotValue) -> CGFloat {
        if let chosen = settings.symbolSize.mapping?(value) { return chosen }
        let range = settings.symbolSize.range
        if let share = symbolSize.share(of: value, settings.symbolSize) {
            let ends = range?.values ?? []
            let low = ends.first ?? 16, high = ends.count > 1 ? ends[ends.count - 1] : 256
            return low + (high - low) * CGFloat(share)
        }
        let index = symbolSize.position(of: value)
        if let values = range?.values, !values.isEmpty { return values[index % values.count] }
        return 64 * CGFloat(index + 1)
    }
}
