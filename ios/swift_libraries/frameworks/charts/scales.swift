// The kinds of scales, and what a program may give as a domain or a range of one.
//
// Used by the scale modifiers of programs; read by the layout and the style scales.
// Uses the values of plottable.swift.
//
// Main parts, in order: ScaleType, domains, automatic domain, ranges, the plot dimension.

import Foundation
import SwiftUI

/// How values are spread over an axis or a set of looks.
public struct ScaleType {
    enum Form: Equatable {
        case linear
        case log
        case date
        case category
        case power(Double)
        case symmetricLog(Double)
    }
    var form: Form

    public static var linear: ScaleType { ScaleType(form: .linear) }
    public static var log: ScaleType { ScaleType(form: .log) }
    public static var date: ScaleType { ScaleType(form: .date) }
    public static var category: ScaleType { ScaleType(form: .category) }
}

extension ScaleType {
    public static func power(exponent: Double) -> ScaleType { ScaleType(form: .power(exponent)) }
    public static var squareRoot: ScaleType { power(exponent: 0.5) }
    public static func symmetricLog(slopeAtZero: Double) -> ScaleType {
        ScaleType(form: .symmetricLog(slopeAtZero))
    }
    public static var symmetricLog: ScaleType { symmetricLog(slopeAtZero: 1) }
}

/// What a domain says about itself.
public struct _ScaleDomainOutputs {
    var values: [PlotValue]?
    /// The two ends, when the domain is a range.
    var isRange = false
    var includesZero: Bool?
    var reversed: Bool?
    var modify: ((inout [PlotValue]) -> Void)?
}

/// The values an axis or a set of looks runs over.
public protocol ScaleDomain {
    func _makeScaleDomain() -> _ScaleDomainOutputs
}

extension ClosedRange: ScaleDomain where Bound: Plottable {
    public func _makeScaleDomain() -> _ScaleDomainOutputs {
        return _ScaleDomainOutputs(values: [plotValue(lowerBound), plotValue(upperBound)], isRange: true)
    }
}

extension Array: ScaleDomain where Element: Plottable {
    public func _makeScaleDomain() -> _ScaleDomainOutputs {
        return _ScaleDomainOutputs(values: map { plotValue($0) })
    }
}

extension ArraySlice: ScaleDomain where Element: Plottable {
    public func _makeScaleDomain() -> _ScaleDomainOutputs {
        return _ScaleDomainOutputs(values: map { plotValue($0) })
    }
}

/// The domain the chart finds in the data, with some things changed.
public struct AutomaticScaleDomain: ScaleDomain {
    var outputs = _ScaleDomainOutputs()

    public func _makeScaleDomain() -> _ScaleDomainOutputs { outputs }
}

extension ScaleDomain where Self == AutomaticScaleDomain {
    public static var automatic: AutomaticScaleDomain { AutomaticScaleDomain() }

    public static func automatic(includesZero: Bool? = nil, reversed: Bool? = nil) -> AutomaticScaleDomain {
        return AutomaticScaleDomain(outputs: _ScaleDomainOutputs(includesZero: includesZero, reversed: reversed))
    }

    public static func automatic<DataValue: Plottable>(
        includesZero: Bool? = nil, reversed: Bool? = nil, dataType: DataValue.Type,
        modifyInferredDomain: @escaping (inout [DataValue]) -> Void
    ) -> AutomaticScaleDomain {
        var outputs = _ScaleDomainOutputs(includesZero: includesZero, reversed: reversed)
        outputs.modify = { values in
            var typed = values.compactMap { typedValue($0, as: DataValue.self) }
            modifyInferredDomain(&typed)
            values = typed.map { plotValue($0) }
        }
        return AutomaticScaleDomain(outputs: outputs)
    }
}

/// What a range says about itself.
public struct _ScaleRangeOutputs<VisualValue> {
    var values: [VisualValue] = []
    /// Whether the values are ends to go between rather than a list to take from.
    var isContinuous = false
    var startPadding: CGFloat = 0
    var endPadding: CGFloat = 0
    var usesPlotDimension = false
}

/// The looks, or the places, a scale gives out.
public protocol ScaleRange {
    associatedtype VisualValue
    func _makeScaleRange() -> _ScaleRangeOutputs<VisualValue>
}

/// A range of places along an axis, in points.
public protocol PositionScaleRange: ScaleRange where VisualValue == CGFloat {}

extension ClosedRange: ScaleRange where Bound: BinaryFloatingPoint {
    public typealias VisualValue = Bound
    public func _makeScaleRange() -> _ScaleRangeOutputs<Bound> {
        return _ScaleRangeOutputs(values: [lowerBound, upperBound], isContinuous: true)
    }
}

extension ClosedRange: PositionScaleRange where Bound == CGFloat {}

extension Array: ScaleRange {
    public typealias VisualValue = Element
    public func _makeScaleRange() -> _ScaleRangeOutputs<Element> { _ScaleRangeOutputs(values: self) }
}

extension Array: PositionScaleRange where Element == CGFloat {}

extension ArraySlice: ScaleRange {
    public typealias VisualValue = Element
    public func _makeScaleRange() -> _ScaleRangeOutputs<Element> { _ScaleRangeOutputs(values: Array(self)) }
}

extension ArraySlice: PositionScaleRange where Element == CGFloat {}

extension Gradient: ScaleRange {
    public typealias VisualValue = Color
    public func _makeScaleRange() -> _ScaleRangeOutputs<Color> {
        return _ScaleRangeOutputs(values: stops.map(\.color), isContinuous: true)
    }
}

extension AnyGradient: ScaleRange {
    public typealias VisualValue = Color
    public func _makeScaleRange() -> _ScaleRangeOutputs<Color> {
        // AnyGradient tells its colours only through a description of itself.
        let stops = Mirror(reflecting: self).descendant("provider", "gradient") as? Gradient
        return _ScaleRangeOutputs(values: stops?.stops.map(\.color) ?? [], isContinuous: true)
    }
}

/// The whole length of the plot, less some room at its ends.
public struct PlotDimensionScaleRange: PositionScaleRange {
    var startPadding: CGFloat = 0
    var endPadding: CGFloat = 0

    public func _makeScaleRange() -> _ScaleRangeOutputs<CGFloat> {
        return _ScaleRangeOutputs(startPadding: startPadding, endPadding: endPadding, usesPlotDimension: true)
    }

    public typealias VisualValue = CGFloat
}

extension PositionScaleRange where Self == PlotDimensionScaleRange {
    public static var plotDimension: PlotDimensionScaleRange { PlotDimensionScaleRange() }

    public static func plotDimension(padding: CGFloat) -> PlotDimensionScaleRange {
        PlotDimensionScaleRange(startPadding: padding, endPadding: padding)
    }

    public static func plotDimension(
        startPadding: CGFloat = 0, endPadding: CGFloat = 0
    ) -> PlotDimensionScaleRange {
        PlotDimensionScaleRange(startPadding: startPadding, endPadding: endPadding)
    }
}
