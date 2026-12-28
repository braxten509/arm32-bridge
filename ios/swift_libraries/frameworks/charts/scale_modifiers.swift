// The modifiers that set scales: of the axes and of styles, symbols, line styles and symbol sizes.
//
// Used by programs on a chart.
// Uses the settings of chart_settings.swift and the scales of scales.swift.
//
// Main parts, in order: axis scales, style scale, symbol scale, line style scale, symbol size scale.

import Foundation
import SwiftUI

extension View {
    nonisolated public func chartXScale<Domain: ScaleDomain, Range: PositionScaleRange>(
        domain: Domain, range: Range, type: ScaleType? = nil
    ) -> some View {
        changingChart {
            $0.x = PlaceScaleSetting(domain: domain._makeScaleDomain(), range: range._makeScaleRange(), type: type)
        }
    }

    nonisolated public func chartXScale<Domain: ScaleDomain>(domain: Domain, type: ScaleType? = nil) -> some View {
        changingChart {
            $0.x.domain = domain._makeScaleDomain()
            $0.x.type = type ?? $0.x.type
        }
    }

    nonisolated public func chartXScale<Range: PositionScaleRange>(
        range: Range, type: ScaleType? = nil
    ) -> some View {
        changingChart {
            $0.x.range = range._makeScaleRange()
            $0.x.type = type ?? $0.x.type
        }
    }

    nonisolated public func chartXScale(type: ScaleType? = nil) -> some View {
        changingChart { $0.x.type = type ?? $0.x.type }
    }

    nonisolated public func chartYScale<Domain: ScaleDomain, Range: PositionScaleRange>(
        domain: Domain, range: Range, type: ScaleType? = nil
    ) -> some View {
        changingChart {
            $0.y = PlaceScaleSetting(domain: domain._makeScaleDomain(), range: range._makeScaleRange(), type: type)
        }
    }

    nonisolated public func chartYScale<Domain: ScaleDomain>(domain: Domain, type: ScaleType? = nil) -> some View {
        changingChart {
            $0.y.domain = domain._makeScaleDomain()
            $0.y.type = type ?? $0.y.type
        }
    }

    nonisolated public func chartYScale<Range: PositionScaleRange>(
        range: Range, type: ScaleType? = nil
    ) -> some View {
        changingChart {
            $0.y.range = range._makeScaleRange()
            $0.y.type = type ?? $0.y.type
        }
    }

    nonisolated public func chartYScale(type: ScaleType? = nil) -> some View {
        changingChart { $0.y.type = type ?? $0.y.type }
    }

    nonisolated public func chartZScale<Domain: ScaleDomain, Range: PositionScaleRange>(
        domain: Domain, range: Range, type: ScaleType? = nil
    ) -> some View {
        changingChart {
            $0.z = PlaceScaleSetting(domain: domain._makeScaleDomain(), range: range._makeScaleRange(), type: type)
        }
    }

    nonisolated public func chartZScale<Domain: ScaleDomain>(domain: Domain, type: ScaleType? = nil) -> some View {
        changingChart {
            $0.z.domain = domain._makeScaleDomain()
            $0.z.type = type ?? $0.z.type
        }
    }

    nonisolated public func chartZScale<Range: PositionScaleRange>(
        range: Range, type: ScaleType? = nil
    ) -> some View {
        changingChart {
            $0.z.range = range._makeScaleRange()
            $0.z.type = type ?? $0.z.type
        }
    }
}

extension View {
    nonisolated public func chartForegroundStyleScale<Domain: ScaleDomain, Range: ScaleRange>(
        domain: Domain, range: Range, type: ScaleType? = nil
    ) -> some View where Range.VisualValue: ShapeStyle {
        changingChart {
            $0.style.domain = domain._makeScaleDomain()
            $0.style.range = converted(range._makeScaleRange()) { AnyShapeStyle($0) }
            $0.style.type = type ?? $0.style.type
        }
    }

    nonisolated public func chartForegroundStyleScale<Domain: ScaleDomain>(
        domain: Domain, type: ScaleType? = nil
    ) -> some View {
        changingChart {
            $0.style.domain = domain._makeScaleDomain()
            $0.style.type = type ?? $0.style.type
        }
    }

    nonisolated public func chartForegroundStyleScale<Range: ScaleRange>(
        range: Range, type: ScaleType? = nil
    ) -> some View where Range.VisualValue: ShapeStyle {
        changingChart {
            $0.style.range = converted(range._makeScaleRange()) { AnyShapeStyle($0) }
            $0.style.type = type ?? $0.style.type
        }
    }

    nonisolated public func chartForegroundStyleScale(type: ScaleType? = nil) -> some View {
        changingChart { $0.style.type = type ?? $0.style.type }
    }

    nonisolated public func chartForegroundStyleScale<DataValue: Plottable, S: ShapeStyle>(
        _ mapping: KeyValuePairs<DataValue, S>
    ) -> some View {
        let pairs = mapping.map { (plotValue($0.key), $0.value) }
        return changingChart {
            $0.style.domain = _ScaleDomainOutputs(values: pairs.map(\.0))
            $0.style.range = converted(_ScaleRangeOutputs(values: pairs.map(\.1))) { AnyShapeStyle($0) }
        }
    }

    nonisolated public func chartForegroundStyleScale<Domain: Collection, S: ShapeStyle>(
        domain: Domain, mapping: @escaping (Domain.Element) -> S
    ) -> some View where Domain.Element: Plottable {
        let values = domain.map { plotValue($0) }
        return changingChart {
            $0.style.domain = _ScaleDomainOutputs(values: values)
            $0.style.mapping = mapped({ (element: Domain.Element) in AnyShapeStyle(mapping(element)) })
        }
    }

    nonisolated public func chartForegroundStyleScale<DataValue: Plottable, S: ShapeStyle>(
        mapping: @escaping (DataValue) -> S
    ) -> some View {
        changingChart {
            $0.style.mapping = mapped({ (element: DataValue) in AnyShapeStyle(mapping(element)) })
        }
    }
}
