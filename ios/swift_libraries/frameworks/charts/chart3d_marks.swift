// The three dimensional forms of points, rectangles and rules, and the surface of a function.
//
// Used by programs inside Chart3D.
// Uses the mark types of the two dimensional files and the solids of chart3d_content.swift.
//
// Main parts, in order: the marks' third value, SurfacePlot.

import Foundation
import SwiftUI

private func solid<X: Plottable, Y: Plottable, Z: Plottable>(
    _ kind: Solid.Kind, _ x: PlottableValue<X>, _ y: PlottableValue<Y>, _ z: PlottableValue<Z>
) -> MarkRecord {
    var record = MarkRecord(kind == .point ? .point : kind == .rectangle ? .rectangle : .rule)
    record.x = Spread(x.channel)
    record.y = Spread(y.channel)
    record.z = Spread(z.channel)
    return record
}

private func solidOf(_ kind: Solid.Kind, _ record: MarkRecord) -> [Solid] {
    var result = Solid(kind)
    result.x = record.x.first
    result.y = record.y.first
    result.z = record.z.first
    result.style = record.style
    result.styleBy = record.styleBy
    return [result]
}

extension PointMark {
    public init(
        x: PlottableValue<some Plottable>, y: PlottableValue<some Plottable>, z: PlottableValue<some Plottable>
    ) {
        record = solid(.point, x, y, z)
    }
}

extension PointMark: Chart3DContent {}
extension PointMark: SolidDescribing {
    var solids: [Solid] { solidOf(.point, record) }
}

extension RectangleMark {
    public init(
        x: PlottableValue<some Plottable>, y: PlottableValue<some Plottable>, z: PlottableValue<some Plottable>
    ) {
        record = solid(.rectangle, x, y, z)
    }
}

extension RectangleMark: Chart3DContent {}
extension RectangleMark: SolidDescribing {
    var solids: [Solid] { solidOf(.rectangle, record) }
}

extension RuleMark {
    public init(
        x: PlottableValue<some Plottable>, y: PlottableValue<some Plottable>, z: PlottableValue<some Plottable>
    ) {
        record = solid(.rule, x, y, z)
    }
}

extension RuleMark: Chart3DContent {}
extension RuleMark: SolidDescribing {
    var solids: [Solid] { solidOf(.rule, record) }
}

/// The surface of a function of two values: its height over each place of the floor.
public struct SurfacePlot: Chart3DContent {
    public typealias Body = Never
    let surface: Solid

    nonisolated public init(x: Text, y: Text, z: Text,
        function: @escaping @Sendable (_ x: Double, _ z: Double) -> Double) {
        var made = Solid(.surface)
        made.names = (x, y, z)
        made.function = function
        surface = made
    }

    nonisolated public init(
        x: LocalizedStringKey, y: LocalizedStringKey, z: LocalizedStringKey,
        function: @escaping @Sendable (_ x: Double, _ z: Double) -> Double
    ) {
        self.init(x: Text(x), y: Text(y), z: Text(z), function: function)
    }

    @_disfavoredOverload
    nonisolated public init(
        x: LocalizedStringResource, y: LocalizedStringResource, z: LocalizedStringResource,
        function: @escaping @Sendable (_ x: Double, _ z: Double) -> Double
    ) {
        self.init(x: Text(x), y: Text(y), z: Text(z), function: function)
    }

    @_disfavoredOverload
    nonisolated public init(
        x: some StringProtocol, y: some StringProtocol, z: some StringProtocol,
        function: @escaping @Sendable (_ x: Double, _ z: Double) -> Double
    ) {
        self.init(x: Text(x), y: Text(y), z: Text(z), function: function)
    }
}

extension SurfacePlot: SolidDescribing {
    var solids: [Solid] { [surface] }
}

extension SurfacePlot: @unchecked Sendable {}
