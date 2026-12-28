// The modifiers of vectorized plots, which read each mark's settings from its own element.
//
// Used by programs on BarPlot, LinePlot and the other plots.
// Uses the changes of chart_content.swift.
//
// Main parts, in order: styles, places, symbols, spoken descriptions.

import Foundation
import SwiftUI

extension VectorizedChartContent {
    nonisolated public func foregroundStyle(
        _ keyPath: KeyPath<DataElement, some ShapeStyle>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { if $0.style == nil { $0.style = AnyShapeStyle($1[keyPath: keyPath]) } }
    }

    nonisolated public func foregroundStyle(
        by value: PlottableProjection<DataElement, some Plottable>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { if $0.style == nil && $0.styleBy == nil { $0.styleBy = value.resolve($1).channel } }
    }

    nonisolated public func position(
        by value: PlottableProjection<DataElement, some Plottable>, axis: Axis? = nil, span: MarkDimension = .automatic
    ) -> some VectorizedChartContent<DataElement> {
        changingElements {
            guard $0.positionBy == nil else { return }
            $0.positionBy = value.resolve($1).channel
            $0.positionAxis = axis
            $0.positionSpan = span
        }
    }

    nonisolated public func opacity(
        _ keyPath: KeyPath<DataElement, CGFloat>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { $0.opacity *= Double($1[keyPath: keyPath]) }
    }

    nonisolated public func lineStyle(
        _ style: KeyPath<DataElement, StrokeStyle>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { if $0.lineStyle == nil { $0.lineStyle = $1[keyPath: style] } }
    }

    nonisolated public func lineStyle(
        by value: PlottableProjection<DataElement, some Plottable>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements {
            if $0.lineStyle == nil && $0.lineStyleBy == nil { $0.lineStyleBy = value.resolve($1).channel }
        }
    }

    nonisolated public func symbol(
        by value: PlottableProjection<DataElement, some Plottable>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { if !$0.hasSymbol { $0.symbolBy = value.resolve($1).channel } }
    }

    nonisolated public func symbolSize(
        _ area: KeyPath<DataElement, CGFloat>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { if !$0.hasSymbolSize { $0.symbolSize = squareOfArea($1[keyPath: area]) } }
    }

    nonisolated public func symbolSize(
        _ size: KeyPath<DataElement, CGSize>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { if !$0.hasSymbolSize { $0.symbolSize = $1[keyPath: size] } }
    }

    nonisolated public func symbolSize(
        by value: PlottableProjection<DataElement, some Plottable>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { if !$0.hasSymbolSize { $0.symbolSizeBy = value.resolve($1).channel } }
    }

    nonisolated public func accessibilityLabel(
        _ label: KeyPath<DataElement, Text>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { $0.label = $0.label ?? $1[keyPath: label] }
    }

    nonisolated public func accessibilityLabel(
        _ labelKey: KeyPath<DataElement, LocalizedStringKey>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { $0.label = $0.label ?? Text($1[keyPath: labelKey]) }
    }

    nonisolated public func accessibilityLabel(
        _ label: KeyPath<DataElement, some StringProtocol>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { $0.label = $0.label ?? Text($1[keyPath: label]) }
    }

    nonisolated public func accessibilityValue(
        _ valueDescription: KeyPath<DataElement, Text>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { $0.spokenValue = $0.spokenValue ?? $1[keyPath: valueDescription] }
    }

    nonisolated public func accessibilityValue(
        _ valueKey: KeyPath<DataElement, LocalizedStringKey>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { $0.spokenValue = $0.spokenValue ?? Text($1[keyPath: valueKey]) }
    }

    nonisolated public func accessibilityValue(
        _ value: KeyPath<DataElement, some StringProtocol>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { $0.spokenValue = $0.spokenValue ?? Text($1[keyPath: value]) }
    }

    nonisolated public func accessibilityIdentifier(
        _ identifier: KeyPath<DataElement, String>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { $0.identifier = $0.identifier ?? $1[keyPath: identifier] }
    }

    nonisolated public func accessibilityHidden(
        _ hidden: KeyPath<DataElement, Bool>
    ) -> some VectorizedChartContent<DataElement> {
        changingElements { $0.isHidden = $0.isHidden ?? $1[keyPath: hidden] }
    }
}

extension ChartContent {
    nonisolated public func accessibilityLabel(_ label: Text) -> some ChartContent {
        changingMarks { $0.label = $0.label ?? label }
    }

    nonisolated public func accessibilityLabel(_ labelKey: LocalizedStringKey) -> some ChartContent {
        accessibilityLabel(Text(labelKey))
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    nonisolated public func accessibilityLabel(_ labelResource: LocalizedStringResource) -> some ChartContent {
        accessibilityLabel(Text(labelResource))
    }

    @_disfavoredOverload
    nonisolated public func accessibilityLabel<S: StringProtocol>(_ label: S) -> some ChartContent {
        accessibilityLabel(Text(label))
    }

    nonisolated public func accessibilityValue(_ valueDescription: Text) -> some ChartContent {
        changingMarks { $0.spokenValue = $0.spokenValue ?? valueDescription }
    }

    nonisolated public func accessibilityValue(_ valueKey: LocalizedStringKey) -> some ChartContent {
        accessibilityValue(Text(valueKey))
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    nonisolated public func accessibilityValue(_ valueResource: LocalizedStringResource) -> some ChartContent {
        accessibilityValue(Text(valueResource))
    }

    @_disfavoredOverload
    nonisolated public func accessibilityValue<S: StringProtocol>(_ value: S) -> some ChartContent {
        accessibilityValue(Text(value))
    }

    nonisolated public func accessibilityIdentifier(_ identifier: String) -> some ChartContent {
        changingMarks { $0.identifier = $0.identifier ?? identifier }
    }

    nonisolated public func accessibilityHidden(_ hidden: Bool) -> some ChartContent {
        changingMarks { $0.isHidden = $0.isHidden ?? hidden }
    }
}
