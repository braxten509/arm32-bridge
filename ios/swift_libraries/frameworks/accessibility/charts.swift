// Charts a screen reader can play as sound, and pictures for a braille display.
//
// Used by games and by our SwiftUI.
// Uses the Objective-C classes of the same names.
//
// Main parts, in order: braille points, a number axis, data points, and the whole chart.

@_exported import Accessibility
import CoreFoundation
import Foundation

extension AXBrailleMap {
    /// How high the pin at `point` stands, from 0 to 1.
    public subscript(point: CGPoint) -> Float {
        get { height(at: point) }
        set { setHeight(newValue, at: point) }
    }
}

extension AXNumericDataAxisDescriptor {
    public var range: ClosedRange<Double> {
        get { __lowerBound...max(__lowerBound, __upperBound) }
        set(newRange) {
            __lowerBound = newRange.lowerBound
            __upperBound = newRange.upperBound
        }
    }

    public var gridlinePositions: [Double] {
        get { __gridlinePositions.map(\.doubleValue) }
        set(newPositions) { __gridlinePositions = newPositions.map(NSNumber.init(value:)) }
    }

    public convenience init(
        title: String, range: ClosedRange<Double>, gridlinePositions: [Double],
        valueDescriptionProvider: @escaping (Double) -> String
    ) {
        self.init(
            __title: title, lowerBound: range.lowerBound, upperBound: range.upperBound,
            gridlinePositions: gridlinePositions.map(NSNumber.init(value:)),
            valueDescriptionProvider: valueDescriptionProvider)
    }

    public convenience init(
        attributedTitle: NSAttributedString, range: ClosedRange<Double>, gridlinePositions: [Double],
        valueDescriptionProvider: @escaping (Double) -> String
    ) {
        self.init(
            __attributedTitle: attributedTitle, lowerBound: range.lowerBound, upperBound: range.upperBound,
            gridlinePositions: gridlinePositions.map(NSNumber.init(value:)),
            valueDescriptionProvider: valueDescriptionProvider)
    }
}

extension AXDataPoint {
    public enum Value {
        case number(Double)
        case category(String)

        fileprivate var object: AXDataPointValue {
            switch self {
            case .number(let number): return AXDataPointValue(__number: number)
            case .category(let category): return AXDataPointValue(__category: category)
            }
        }
    }

    public convenience init(x: Double, y: Double? = nil, additionalValues: [Value] = [], label: String? = nil) {
        self.init(
            __x: Value.number(x).object, y: y.map { Value.number($0).object },
            additionalValues: additionalValues.map(\.object), label: label)
    }

    public convenience init(x: String, y: Double? = nil, additionalValues: [Value] = [], label: String? = nil) {
        self.init(
            __x: Value.category(x).object, y: y.map { Value.number($0).object },
            additionalValues: additionalValues.map(\.object), label: label)
    }
}

extension AXChartDescriptor {
    public var xAxis: any AXDataAxisDescriptor {
        get { __xAxis }
        set(newAxis) { __xAxis = newAxis }
    }

    public var additionalAxes: [any AXDataAxisDescriptor] {
        get { __additionalAxes ?? [] }
        set(newAdditionalAxes) { __additionalAxes = newAdditionalAxes }
    }

    public convenience init(
        title: String? = nil, summary: String? = nil, xAxis: any AXDataAxisDescriptor,
        yAxis: AXNumericDataAxisDescriptor? = nil, additionalAxes: [any AXDataAxisDescriptor] = [],
        series: [AXDataSeriesDescriptor]
    ) {
        self.init(
            __title: title, summary: summary, xAxisDescriptor: xAxis, yAxisDescriptor: yAxis,
            additionalAxes: additionalAxes, series: series)
    }

    public convenience init(
        attributedTitle: NSAttributedString? = nil, summary: String? = nil, xAxis: any AXDataAxisDescriptor,
        yAxis: AXNumericDataAxisDescriptor? = nil, additionalAxes: [any AXDataAxisDescriptor] = [],
        series: [AXDataSeriesDescriptor]
    ) {
        self.init(
            __attributedTitle: attributedTitle, summary: summary, xAxisDescriptor: xAxis, yAxisDescriptor: yAxis,
            additionalAxes: additionalAxes, series: series)
    }
}
