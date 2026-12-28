// The modifiers of the symbol, line style and symbol size scales.
//
// Used by programs on a chart.
// Uses the settings of chart_settings.swift and the scales of scales.swift.
//
// Main parts, in order: the helpers, symbol scale, line style scale, symbol size scale.

import Foundation
import SwiftUI

/// A range with each of its looks turned into the type the chart keeps.
func converted<From, To>(
    _ range: _ScaleRangeOutputs<From>, _ change: (From) -> To
) -> _ScaleRangeOutputs<To> {
    return _ScaleRangeOutputs(values: range.values.map(change), isContinuous: range.isContinuous)
}

/// A program's mapping, asked with the chart's own values.
func mapped<Value: Plottable, Look>(_ mapping: @escaping (Value) -> Look) -> (PlotValue) -> Look? {
    return { value in typedValue(value, as: Value.self).map(mapping) }
}

extension View {
    nonisolated public func chartSymbolScale<Domain: ScaleDomain, Range: ScaleRange>(
        domain: Domain, range: Range
    ) -> some View where Range.VisualValue: ChartSymbolShape {
        changingChart {
            $0.symbol.domain = domain._makeScaleDomain()
            $0.symbol.range = converted(range._makeScaleRange()) { AnyChartSymbolShape($0) }
        }
    }

    nonisolated public func chartSymbolScale<Domain: ScaleDomain>(domain: Domain) -> some View {
        changingChart {
            $0.symbol.domain = domain._makeScaleDomain()
        }
    }

    nonisolated public func chartSymbolScale<Range: ScaleRange>(
        range: Range
    ) -> some View where Range.VisualValue: ChartSymbolShape {
        changingChart {
            $0.symbol.range = converted(range._makeScaleRange()) { AnyChartSymbolShape($0) }
        }
    }

    nonisolated public func chartSymbolScale<DataValue: Plottable, S: ChartSymbolShape>(
        _ mapping: KeyValuePairs<DataValue, S>
    ) -> some View {
        let pairs = mapping.map { (plotValue($0.key), $0.value) }
        return changingChart {
            $0.symbol.domain = _ScaleDomainOutputs(values: pairs.map(\.0))
            $0.symbol.range = converted(_ScaleRangeOutputs(values: pairs.map(\.1))) { AnyChartSymbolShape($0) }
        }
    }

    nonisolated public func chartSymbolScale<Domain: Collection, S: ChartSymbolShape>(
        domain: Domain, mapping: @escaping (Domain.Element) -> S
    ) -> some View where Domain.Element: Plottable {
        let values = domain.map { plotValue($0) }
        return changingChart {
            $0.symbol.domain = _ScaleDomainOutputs(values: values)
            $0.symbol.mapping = mapped({ (element: Domain.Element) in AnyChartSymbolShape(mapping(element)) })
        }
    }

    nonisolated public func chartSymbolScale<DataValue: Plottable, S: ChartSymbolShape>(
        mapping: @escaping (DataValue) -> S
    ) -> some View {
        changingChart {
            $0.symbol.mapping = mapped({ (element: DataValue) in AnyChartSymbolShape(mapping(element)) })
        }
    }

    @_disfavoredOverload
    nonisolated public func chartSymbolScale<Domain: ScaleDomain>(
        domain: Domain, range: [any ChartSymbolShape]
    ) -> some View {
        let shapes = range.map { AnyChartSymbolShape($0) }
        return changingChart {
            $0.symbol.domain = domain._makeScaleDomain()
            $0.symbol.range = _ScaleRangeOutputs(values: shapes)
        }
    }

    @_disfavoredOverload
    nonisolated public func chartSymbolScale(range: [any ChartSymbolShape]) -> some View {
        let shapes = range.map { AnyChartSymbolShape($0) }
        return changingChart { $0.symbol.range = _ScaleRangeOutputs(values: shapes) }
    }

    @_disfavoredOverload
    nonisolated public func chartSymbolScale<DataValue: Plottable>(
        _ mapping: KeyValuePairs<DataValue, any ChartSymbolShape>
    ) -> some View {
        let pairs = mapping.map { (plotValue($0.key), AnyChartSymbolShape($0.value)) }
        return changingChart {
            $0.symbol.domain = _ScaleDomainOutputs(values: pairs.map(\.0))
            $0.symbol.range = _ScaleRangeOutputs(values: pairs.map(\.1))
        }
    }
}

extension View {
    nonisolated public func chartLineStyleScale<Domain: ScaleDomain, Range: ScaleRange>(
        domain: Domain, range: Range
    ) -> some View where Range.VisualValue == StrokeStyle {
        changingChart {
            $0.lineStyle.domain = domain._makeScaleDomain()
            $0.lineStyle.range = converted(range._makeScaleRange()) { $0 }
        }
    }

    nonisolated public func chartLineStyleScale<Domain: ScaleDomain>(domain: Domain) -> some View {
        changingChart {
            $0.lineStyle.domain = domain._makeScaleDomain()
        }
    }

    nonisolated public func chartLineStyleScale<Range: ScaleRange>(
        range: Range
    ) -> some View where Range.VisualValue == StrokeStyle {
        changingChart {
            $0.lineStyle.range = converted(range._makeScaleRange()) { $0 }
        }
    }

    nonisolated public func chartLineStyleScale<DataValue: Plottable>(
        _ mapping: KeyValuePairs<DataValue, StrokeStyle>
    ) -> some View {
        let pairs = mapping.map { (plotValue($0.key), $0.value) }
        return changingChart {
            $0.lineStyle.domain = _ScaleDomainOutputs(values: pairs.map(\.0))
            $0.lineStyle.range = converted(_ScaleRangeOutputs(values: pairs.map(\.1))) { $0 }
        }
    }

    nonisolated public func chartLineStyleScale<Domain: Collection>(
        domain: Domain, mapping: @escaping (Domain.Element) -> StrokeStyle
    ) -> some View where Domain.Element: Plottable {
        let values = domain.map { plotValue($0) }
        return changingChart {
            $0.lineStyle.domain = _ScaleDomainOutputs(values: values)
            $0.lineStyle.mapping = mapped({ (element: Domain.Element) in mapping(element) })
        }
    }

    nonisolated public func chartLineStyleScale<DataValue: Plottable>(
        mapping: @escaping (DataValue) -> StrokeStyle
    ) -> some View {
        changingChart {
            $0.lineStyle.mapping = mapped({ (element: DataValue) in mapping(element) })
        }
    }
}

extension View {
    nonisolated public func chartSymbolSizeScale<Domain: ScaleDomain, Range: ScaleRange>(
        domain: Domain, range: Range, type: ScaleType? = nil
    ) -> some View where Range.VisualValue == CGFloat {
        changingChart {
            $0.symbolSize.domain = domain._makeScaleDomain()
            $0.symbolSize.range = converted(range._makeScaleRange()) { $0 }
            $0.symbolSize.type = type ?? $0.symbolSize.type
        }
    }

    nonisolated public func chartSymbolSizeScale<Domain: ScaleDomain>(
        domain: Domain, type: ScaleType? = nil
    ) -> some View {
        changingChart {
            $0.symbolSize.domain = domain._makeScaleDomain()
            $0.symbolSize.type = type ?? $0.symbolSize.type
        }
    }

    nonisolated public func chartSymbolSizeScale<Range: ScaleRange>(
        range: Range, type: ScaleType? = nil
    ) -> some View where Range.VisualValue == CGFloat {
        changingChart {
            $0.symbolSize.range = converted(range._makeScaleRange()) { $0 }
            $0.symbolSize.type = type ?? $0.symbolSize.type
        }
    }

    nonisolated public func chartSymbolSizeScale(type: ScaleType? = nil) -> some View {
        changingChart { $0.symbolSize.type = type ?? $0.symbolSize.type }
    }

    nonisolated public func chartSymbolSizeScale<DataValue: Plottable>(
        _ mapping: KeyValuePairs<DataValue, CGFloat>
    ) -> some View {
        let pairs = mapping.map { (plotValue($0.key), $0.value) }
        return changingChart {
            $0.symbolSize.domain = _ScaleDomainOutputs(values: pairs.map(\.0))
            $0.symbolSize.range = converted(_ScaleRangeOutputs(values: pairs.map(\.1))) { $0 }
        }
    }

    nonisolated public func chartSymbolSizeScale<Domain: Collection>(
        domain: Domain, mapping: @escaping (Domain.Element) -> CGFloat
    ) -> some View where Domain.Element: Plottable {
        let values = domain.map { plotValue($0) }
        return changingChart {
            $0.symbolSize.domain = _ScaleDomainOutputs(values: values)
            $0.symbolSize.mapping = mapped({ (element: Domain.Element) in mapping(element) })
        }
    }

    nonisolated public func chartSymbolSizeScale<DataValue: Plottable>(
        mapping: @escaping (DataValue) -> CGFloat
    ) -> some View {
        changingChart {
            $0.symbolSize.mapping = mapped({ (element: DataValue) in mapping(element) })
        }
    }
}
