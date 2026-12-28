// What a screen reader is told: an element for each mark, and the chart's description for graphs as sound.
//
// Used by the chart view and the scrolled plot.
// Uses the drawn marks of mark_geometry.swift and the Accessibility framework's chart descriptor.
//
// Main parts, in order: the descriptor, the elements.

import Accessibility
import Foundation
import SwiftUI

struct ChartDescription: AXChartDescriptorRepresentable {
    let layout: ChartLayout
    let marks: [DrawnMark]

    private func title(_ scale: PlaceScale, _ fallback: String) -> String {
        return scale.label?._resolveText(in: EnvironmentValues()) ?? fallback
    }

    private func axis(_ scale: PlaceScale, _ fallback: String) -> AXNumericDataAxisDescriptor {
        let low = scale.low, high = max(scale.high, scale.low)
        let isDate = scale.kind == .dates
        let calendar = scale.calendar
        return AXNumericDataAxisDescriptor(
            title: title(scale, fallback), range: low...high, gridlinePositions: []
        ) { value in
            guard isDate else { return PlotValue.number(value).name }
            let date = Date(timeIntervalSinceReferenceDate: value)
            return DateStep(unit: .day, count: 1).name(date, calendar)
        }
    }

    func makeChartDescriptor() -> AXChartDescriptor {
        let across: any AXDataAxisDescriptor
        if layout.x.kind == .categories {
            across = AXCategoricalDataAxisDescriptor(title: title(layout.x, "x"), categoryOrder: layout.x.categories)
        } else {
            across = axis(layout.x, "x")
        }
        var names: [String] = []
        var points: [String: [AXDataPoint]] = [:]
        var isContinuous = false
        for mark in layout.data.marks where mark.record.isHidden != true {
            let record = mark.record
            guard record.kind != .sector, let place = record.x.first?.value else { continue }
            let amount = record.y.first?.value.number
            let name = record.styleBy?.value.name ?? title(layout.y, "y")
            if points[name] == nil { names.append(name) }
            if let number = place.number, layout.x.kind != .categories {
                points[name, default: []].append(AXDataPoint(x: number, y: amount))
            } else {
                points[name, default: []].append(AXDataPoint(x: place.name, y: amount))
            }
            isContinuous = isContinuous || record.kind == .line || record.kind == .area
        }
        for mark in marks where mark.record.kind == .sector && mark.record.isHidden != true {
            let name = title(layout.y, "Sectors")
            if points[name] == nil { names.append(name) }
            points[name, default: []].append(
                AXDataPoint(x: mark.spokenPlace, y: mark.record.angle?.value.number))
        }
        let series = names.map {
            AXDataSeriesDescriptor(name: $0, isContinuous: isContinuous, dataPoints: points[$0] ?? [])
        }
        return AXChartDescriptor(
            title: nil, summary: nil, xAxis: across, yAxis: axis(layout.y, "y"), additionalAxes: [], series: series)
    }

    func updateChartDescriptor(_ descriptor: AXChartDescriptor) {
        let fresh = makeChartDescriptor()
        descriptor.xAxis = fresh.xAxis
        descriptor.yAxis = fresh.yAxis
        descriptor.series = fresh.series
    }
}

/// An invisible element over each mark, so that a finger can find and hear it.
struct MarkElements: View {
    let marks: [DrawnMark]
    let plot: CGRect

    var body: some View {
        // Beyond this many, single marks are of no help to anyone; the description still has them all.
        let shown = marks.count > 200 ? [] : marks.filter { $0.record.isHidden != true && !$0.bounds.isNull }
        ChartPlacing {
            ForEach(shown) { mark in
                element(mark)
            }
        }
        .allowsHitTesting(false)
        .placed(.zero, width: plot.maxX, height: plot.maxY)
    }

    private func element(_ mark: DrawnMark) -> some View {
        let record = mark.record
        let bounds = mark.bounds.offsetBy(dx: plot.minX, dy: plot.minY)
        return Color.clear
            .frame(width: max(bounds.width, 4), height: max(bounds.height, 4))
            .accessibilityElement()
            .accessibilityLabel(record.label ?? Text(verbatim: mark.spokenPlace))
            .accessibilityValue(record.spokenValue ?? Text(verbatim: mark.spokenAmount))
            .accessibilityIdentifier(record.identifier ?? "")
            .placed(CGPoint(x: bounds.midX, y: bounds.midY), anchor: .center)
    }
}
