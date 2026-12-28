// The legend: a symbol and a name for each series, or a strip of colours for numbers.
//
// Used by the layout, which measures it, and the chart view, which shows it.
// Uses the look scales of look_scales.swift.
//
// Main parts, in order: an entry, gathering entries, measuring, the view.

import Foundation
import SwiftUI
import UIKit

struct LegendEntry: Identifiable {
    var id: Int
    var name: String
    var style = AnyShapeStyle(HierarchicalShapeStyle.secondary)
    var symbol = AnyChartSymbolShape(BasicChartSymbolShape.circle)
    var dashes: StrokeStyle?
    /// The colours of a numeric scale, shown as one strip between two numbers.
    var strip: [Color] = []
    var high = ""
}

func legendEntries(_ looks: LookScales, _ marks: [MarkRecord]) -> [LegendEntry] {
    if let numbers = looks.style.numbers {
        let low = PlotValue.number(numbers.lowerBound), high = PlotValue.number(numbers.upperBound)
        let steps = (0...4).map { numbers.lowerBound + (numbers.upperBound - numbers.lowerBound) * Double($0) / 4 }
        let colors = steps.compactMap { plainColor(looks.style(for: .number($0))) }
        return [LegendEntry(id: 0, name: low.name, strip: colors, high: high.name)]
    }
    var values = looks.style.values
    var byStyle = true
    if values.isEmpty {
        byStyle = false
        values = looks.symbol.values.isEmpty ? looks.lineStyle.values : looks.symbol.values
    }
    return values.enumerated().map { index, value in
        var entry = LegendEntry(id: index, name: value.name)
        if byStyle { entry.style = looks.style(for: value) }
        let marked = marks.first {
            $0.styleBy?.value == value || $0.symbolBy?.value == value || $0.lineStyleBy?.value == value
        }
        if let symbol = marked?.symbolBy?.value {
            entry.symbol = looks.symbolShape(for: symbol)
        } else if let symbol = marked?.symbolShape {
            entry.symbol = symbol
        }
        if let dashing = marked?.lineStyleBy?.value { entry.dashes = looks.dashing(for: dashing) }
        return entry
    }
}

private let legendGap: CGFloat = 8
/// The space between an entry's symbol and its name.
private let symbolGap: CGFloat = 5
/// The space between the lines of a legend that stands at a side of the plot.
private let columnGap: CGFloat = 8

/// Text takes whole pixels, rounded up.
private func onPixels(_ length: CGFloat, _ pixels: CGFloat) -> CGFloat {
    return (length * pixels).rounded(.up) / pixels
}

private func entryWidth(_ entry: LegendEntry, _ font: UIFont, _ pixels: CGFloat) -> CGFloat {
    let width = (entry.name as NSString).size(withAttributes: [.font: font]).width
    return (entry.dashes == nil ? 8 : 18) + symbolGap + onPixels(width, pixels)
}

/// The entries in lines that each fit the width.
private func legendRows(_ entries: [LegendEntry], within width: CGFloat, pixels: CGFloat) -> [[LegendEntry]] {
    let font = UIFont.preferredFont(forTextStyle: .caption2)
    var rows: [[LegendEntry]] = []
    var used: CGFloat = 0
    for entry in entries {
        let own = entryWidth(entry, font, pixels)
        if rows.isEmpty || used + legendGap + own > width {
            rows.append([entry])
            used = own
        } else {
            rows[rows.count - 1].append(entry)
            used += legendGap + own
        }
    }
    return rows
}

func legendMeasure(_ entries: [LegendEntry], within width: CGFloat, column: Bool, pixels: CGFloat) -> CGSize {
    let font = UIFont.preferredFont(forTextStyle: .caption2)
    let line = onPixels(font.lineHeight, pixels)
    if entries.first?.strip.isEmpty == false {
        return CGSize(width: column ? 60 : width, height: line + 14)
    }
    if column {
        let widest = entries.map { entryWidth($0, font, pixels) }.max() ?? 0
        let lines = CGFloat(entries.count)
        return CGSize(width: min(widest, width), height: line * lines + columnGap * (lines - 1))
    }
    let rows = legendRows(entries, within: width, pixels: pixels)
    return CGSize(width: width, height: line * CGFloat(rows.count))
}

struct LegendView: View {
    let entries: [LegendEntry]
    let width: CGFloat
    let column: Bool
    var alignment: Alignment?
    @Environment(\.displayScale) var pixels

    var body: some View {
        if let first = entries.first, !first.strip.isEmpty {
            VStack(spacing: 2) {
                LinearGradient(colors: first.strip, startPoint: .leading, endPoint: .trailing)
                    .frame(height: 10)
                    .clipShape(RoundedRectangle(cornerRadius: 2))
                HStack {
                    Text(first.name)
                    Spacer()
                    Text(first.high)
                }
                .font(.caption2)
                .foregroundStyle(.secondary)
            }
        } else if column {
            VStack(alignment: .leading, spacing: columnGap) {
                ForEach(entries) { LegendItem(entry: $0) }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: alignment ?? .topLeading)
        } else {
            let rows = legendRows(entries, within: width, pixels: pixels)
            VStack(alignment: alignment?.horizontal ?? .leading, spacing: 0) {
                ForEach(0..<rows.count, id: \.self) { row in
                    HStack(spacing: legendGap) {
                        ForEach(rows[row]) { LegendItem(entry: $0) }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: alignment ?? .leading)
        }
    }
}

private struct LegendItem: View {
    let entry: LegendEntry

    var body: some View {
        HStack(spacing: symbolGap) {
            if let dashes = entry.dashes {
                Path { path in
                    path.move(to: CGPoint(x: 0, y: 4))
                    path.addLine(to: CGPoint(x: 18, y: 4))
                }
                .stroke(entry.style, style: dashes)
                .frame(width: 18, height: 8)
            } else {
                entry.symbol.fill(entry.style).frame(width: 8, height: 8)
            }
            Text(verbatim: entry.name)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
    }
}
