// AxisMarks and the choice of the values it stands at.
//
// Used by the chart's axis modifiers and by the layout, which asks it for values and pieces.
// Uses the protocols of axis_protocols.swift and the steps of tick_steps.swift.
//
// Main parts, in order: what the layout reads, preset, position, values, AxisValue, AxisMarks.

import Foundation
import SwiftUI

/// One `AxisMarks` of an axis, as the layout reads it.
struct AxisMarksSpec {
    var preset: AxisMarkPreset = .automatic
    var position: AxisMarkPosition = .automatic
    var values: AxisMarkValues = .automatic
    var pieces: (AxisValue) -> [AxisPiece]
}

/// Which of a preset's ways of placing marks is asked for.
public struct AxisMarkPreset: CustomStringConvertible {
    enum Form: String { case automatic, extended, aligned, inset }
    var form: Form

    public static var automatic: AxisMarkPreset { AxisMarkPreset(form: .automatic) }
    public static var extended: AxisMarkPreset { AxisMarkPreset(form: .extended) }
    public static var aligned: AxisMarkPreset { AxisMarkPreset(form: .aligned) }
    public static var inset: AxisMarkPreset { AxisMarkPreset(form: .inset) }
    public var description: String { form.rawValue }
}

/// The side of the plot an axis is drawn on.
public struct AxisMarkPosition: CustomStringConvertible {
    enum Side: String { case automatic, leading, trailing, top, bottom }
    var side: Side

    public static var automatic: AxisMarkPosition { AxisMarkPosition(side: .automatic) }
    public static var leading: AxisMarkPosition { AxisMarkPosition(side: .leading) }
    public static var trailing: AxisMarkPosition { AxisMarkPosition(side: .trailing) }
    public static var top: AxisMarkPosition { AxisMarkPosition(side: .top) }
    public static var bottom: AxisMarkPosition { AxisMarkPosition(side: .bottom) }
    public var description: String { side.rawValue }
}

/// Which values of an axis get marks.
public struct AxisMarkValues: CustomStringConvertible {
    enum Rule {
        case automatic(count: Int?, minimumStride: Double?)
        case every(DateStep, Calendar?)
        case stride(Double)
        case these([PlotValue])
    }

    var rule: Rule
    var roundLower: Bool?
    var roundUpper: Bool?

    public static var automatic: AxisMarkValues { AxisMarkValues(rule: .automatic(count: nil, minimumStride: nil)) }

    public static func automatic(
        desiredCount: Int? = nil, roundLowerBound: Bool? = nil, roundUpperBound: Bool? = nil
    ) -> AxisMarkValues {
        return AxisMarkValues(rule: .automatic(count: desiredCount, minimumStride: nil),
                              roundLower: roundLowerBound, roundUpper: roundUpperBound)
    }

    public static func automatic<P: BinaryFloatingPoint>(
        minimumStride: P, desiredCount: Int? = nil, roundLowerBound: Bool? = nil, roundUpperBound: Bool? = nil
    ) -> AxisMarkValues {
        return AxisMarkValues(rule: .automatic(count: desiredCount, minimumStride: Double(minimumStride)),
                              roundLower: roundLowerBound, roundUpper: roundUpperBound)
    }

    public static func stride(
        by component: Calendar.Component, count: Int = 1, roundLowerBound: Bool? = nil,
        roundUpperBound: Bool? = nil, calendar: Calendar? = nil
    ) -> AxisMarkValues {
        return AxisMarkValues(rule: .every(DateStep(unit: component, count: max(count, 1)), calendar),
                              roundLower: roundLowerBound, roundUpper: roundUpperBound)
    }

    public static func stride<P: BinaryFloatingPoint>(
        by stepSize: P, roundLowerBound: Bool? = nil, roundUpperBound: Bool? = nil
    ) -> AxisMarkValues {
        return AxisMarkValues(rule: .stride(Double(stepSize)), roundLower: roundLowerBound,
                              roundUpper: roundUpperBound)
    }

    public var description: String { "\(rule)" }
}

/// The value an axis mark is being made for.
public struct AxisValue: @unchecked Sendable {
    let value: PlotValue
    public let index: Int
    public let count: Int

    public func `as`<P: Plottable>(_ type: P.Type) -> P? { typedValue(value, as: type) }
}

/// The marks of an axis, made anew for each of its values.
public struct AxisMarks<Content: AxisMark>: AxisContent {
    var spec: AxisMarksSpec

    public init(
        preset: AxisMarkPreset = .automatic, position: AxisMarkPosition = .automatic,
        values: AxisMarkValues = .automatic, @AxisMarkBuilder content: @escaping (AxisValue) -> Content
    ) {
        spec = AxisMarksSpec(preset: preset, position: position, values: values,
                             pieces: { axisPieces(of: content($0)) })
    }

    public init<Value: Plottable>(
        preset: AxisMarkPreset = .automatic, position: AxisMarkPosition = .automatic, values: [Value],
        @AxisMarkBuilder content: @escaping (AxisValue) -> Content
    ) {
        self.init(preset: preset, position: position, values: listed(values), content: content)
    }

    public init(
        preset: AxisMarkPreset = .automatic, position: AxisMarkPosition = .automatic,
        values: AxisMarkValues = .automatic, @AxisMarkBuilder content: @escaping () -> Content
    ) {
        spec = AxisMarksSpec(preset: preset, position: position, values: values,
                             pieces: { _ in axisPieces(of: content()) })
    }

    public init<Value: Plottable>(
        preset: AxisMarkPreset = .automatic, position: AxisMarkPosition = .automatic, values: [Value],
        @AxisMarkBuilder content: @escaping () -> Content
    ) {
        self.init(preset: preset, position: position, values: listed(values), content: content)
    }
}

extension AxisMarks: AxisDescribing {
    var axisSpecs: [AxisMarksSpec] { [spec] }
}

private func listed<Value: Plottable>(_ values: [Value]) -> AxisMarkValues {
    return AxisMarkValues(rule: .these(values.map { plotValue($0) }))
}

/// The grid line and label a mark list without content stands for.
private func plainPieces(_ stroke: StrokeStyle?, _ label: AxisLabelSpec) -> [AxisPiece] {
    return [.gridLine(AxisLineSpec(stroke: stroke)), .label(label)]
}

// In the plain extension, each with its own `where`: the symbol is then the one Apple's has.
extension AxisMarks {
    public init<Format: FormatStyle>(
        format: Format, preset: AxisMarkPreset = .automatic, position: AxisMarkPosition = .automatic,
        values: AxisMarkValues = .automatic, stroke: StrokeStyle? = nil
    ) where Content == Never, Format.FormatInput: Plottable, Format.FormatOutput == String {
        var label = AxisLabelSpec()
        label.format = formatting(format)
        spec = AxisMarksSpec(preset: preset, position: position, values: values,
                             pieces: { _ in plainPieces(stroke, label) })
    }

    public init<Value: Plottable, Format: FormatStyle>(
        format: Format, preset: AxisMarkPreset = .automatic, position: AxisMarkPosition = .automatic,
        values: [Value], stroke: StrokeStyle? = nil
    ) where Content == Never, Value == Format.FormatInput, Format.FormatOutput == String {
        self.init(format: format, preset: preset, position: position, values: listed(values), stroke: stroke)
    }

    public init(
        preset: AxisMarkPreset = .automatic, position: AxisMarkPosition = .automatic,
        values: AxisMarkValues = .automatic, stroke: StrokeStyle? = nil
    ) where Content == Never {
        spec = AxisMarksSpec(preset: preset, position: position, values: values,
                             pieces: { _ in plainPieces(stroke, AxisLabelSpec()) })
    }

    public init<Value: Plottable>(
        preset: AxisMarkPreset = .automatic, position: AxisMarkPosition = .automatic, values: [Value],
        stroke: StrokeStyle? = nil
    ) where Content == Never {
        self.init(preset: preset, position: position, values: listed(values), stroke: stroke)
    }
}

/// Text for a value by a format style of the program's type.
func formatting<Format: FormatStyle>(
    _ format: Format
) -> (PlotValue) -> String? where Format.FormatInput: Plottable, Format.FormatOutput == String {
    return { value in typedValue(value, as: Format.FormatInput.self).map { format.format($0) } }
}
