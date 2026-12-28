// The shapes that stand for points: the built in ones, and a program's own.
//
// Used by point and line marks, the legend and the symbol scale.
// Uses SwiftUI's shapes and paths.
//
// Main parts, in order: ChartSymbolShape, stroked and erased symbols, Circle, BasicChartSymbolShape.

import Foundation
import SwiftUI

/// A shape that can mark a point of a chart.
public protocol ChartSymbolShape: Shape {
    /// The part of its square it is drawn into, so that all symbols look about as big.
    var perceptualUnitRect: CGRect { get }
}

extension ChartSymbolShape where Self: InsettableShape {
    public func strokeBorder(lineWidth: CGFloat = 1) -> some ChartSymbolShape {
        return StrokedSymbol(shape: self, style: StrokeStyle(lineWidth: lineWidth))
    }

    public func strokeBorder(style: StrokeStyle) -> some ChartSymbolShape {
        return StrokedSymbol(shape: self, style: style)
    }
}

/// The outline of a symbol, drawn inside its edge.
struct StrokedSymbol<Base: ChartSymbolShape & InsettableShape>: ChartSymbolShape {
    var shape: Base
    var style: StrokeStyle

    nonisolated func path(in rect: CGRect) -> Path {
        return shape.inset(by: style.lineWidth / 2).path(in: rect).strokedPath(style)
    }

    var perceptualUnitRect: CGRect { shape.perceptualUnitRect }
}

/// Any symbol behind one type.
@frozen
public struct AnyChartSymbolShape: ChartSymbolShape {
    let storage: any ChartSymbolShape

    public init(_ content: any ChartSymbolShape) { storage = content }

    nonisolated public func path(in rect: CGRect) -> Path { storage.path(in: rect) }

    public var perceptualUnitRect: CGRect { storage.perceptualUnitRect }

    public typealias AnimatableData = EmptyAnimatableData
}

extension Circle: ChartSymbolShape {
    public var perceptualUnitRect: CGRect { CGRect(x: 0, y: 0, width: 1, height: 1) }
}

/// The symbols charts give series on their own.
public struct BasicChartSymbolShape: ChartSymbolShape {
    enum Form: CaseIterable {
        case circle, square, triangle, diamond, pentagon, plus, cross, asterisk
    }

    var form: Form
    var outline: CGFloat?

    nonisolated public func path(in rect: CGRect) -> Path {
        let whole = filled(in: outline.map { rect.insetBy(dx: $0 / 2, dy: $0 / 2) } ?? rect)
        return outline.map { whole.strokedPath(StrokeStyle(lineWidth: $0)) } ?? whole
    }

    public var perceptualUnitRect: CGRect {
        let grow: CGFloat
        switch form {
        case .circle, .plus, .cross, .asterisk: grow = 0
        case .square: grow = -0.06
        case .triangle: grow = 0.1
        case .diamond: grow = 0.1
        case .pentagon: grow = 0.04
        }
        return CGRect(x: -grow / 2, y: -grow / 2, width: 1 + grow, height: 1 + grow)
    }

    public func strokeBorder(lineWidth: CGFloat = 1) -> some ChartSymbolShape {
        var stroked = self
        stroked.outline = lineWidth
        return stroked
    }

    public typealias AnimatableData = EmptyAnimatableData

    nonisolated private func filled(in rect: CGRect) -> Path {
        switch form {
        case .circle: return Path(ellipseIn: rect)
        case .square: return Path(rect)
        case .triangle:
            return polygon([(0.5, 0), (1, 0.866), (0, 0.866)], in: rect, down: 0.067)
        case .diamond: return polygon([(0.5, 0), (1, 0.5), (0.5, 1), (0, 0.5)], in: rect)
        case .pentagon:
            let corners = (0..<5).map { index -> (CGFloat, CGFloat) in
                let angle = CGFloat(index) * 2 * .pi / 5 - .pi / 2
                return (0.5 + 0.5 * cos(angle), 0.5 + 0.5 * sin(angle))
            }
            return polygon(corners, in: rect)
        case .plus: return bars(in: rect, angles: [0, .pi / 2])
        case .cross: return bars(in: rect, angles: [.pi / 4, -.pi / 4])
        case .asterisk: return bars(in: rect, angles: [.pi / 2, .pi / 6, -.pi / 6])
        }
    }

    nonisolated private func polygon(_ corners: [(CGFloat, CGFloat)], in rect: CGRect, down: CGFloat = 0) -> Path {
        var path = Path()
        for (index, corner) in corners.enumerated() {
            let point = CGPoint(x: rect.minX + corner.0 * rect.width, y: rect.minY + (corner.1 + down) * rect.height)
            if index == 0 { path.move(to: point) } else { path.addLine(to: point) }
        }
        path.closeSubpath()
        return path
    }

    /// Lines through the middle, a quarter of the symbol thick.
    nonisolated private func bars(in rect: CGRect, angles: [CGFloat]) -> Path {
        let half = min(rect.width, rect.height) / 2
        var path = Path()
        for angle in angles {
            path.move(to: CGPoint(x: rect.midX - half * cos(angle), y: rect.midY - half * sin(angle)))
            path.addLine(to: CGPoint(x: rect.midX + half * cos(angle), y: rect.midY + half * sin(angle)))
        }
        return path.strokedPath(StrokeStyle(lineWidth: half / 2))
    }
}

extension ChartSymbolShape where Self == BasicChartSymbolShape {
    public static var circle: BasicChartSymbolShape { BasicChartSymbolShape(form: .circle) }
    public static var square: BasicChartSymbolShape { BasicChartSymbolShape(form: .square) }
    public static var triangle: BasicChartSymbolShape { BasicChartSymbolShape(form: .triangle) }
    public static var diamond: BasicChartSymbolShape { BasicChartSymbolShape(form: .diamond) }
    public static var pentagon: BasicChartSymbolShape { BasicChartSymbolShape(form: .pentagon) }
    public static var plus: BasicChartSymbolShape { BasicChartSymbolShape(form: .plus) }
    public static var cross: BasicChartSymbolShape { BasicChartSymbolShape(form: .cross) }
    public static var asterisk: BasicChartSymbolShape { BasicChartSymbolShape(form: .asterisk) }
}
