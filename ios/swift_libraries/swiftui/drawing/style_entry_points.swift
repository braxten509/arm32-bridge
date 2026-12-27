// The calls each paint style offers by its own name, and the paint used on top of materials.
//
// Used by compiled programs that call a style's entry points directly.
// Uses the shared shape drawing and the style resolving of `shape_styles.swift`.
//
// Main parts, in order: type information, shape views, shape filling, and material foregrounds.

import CoreGraphics
import Foundation

extension Color.ResolvedHDR {
    public static func _apply(to type: inout _ShapeStyle_ShapeType) {}
}

extension Color.ResolvedHDR._Animatable {
    public static func += (first: inout Self, second: Self) { first = first + second }
    public static func -= (first: inout Self, second: Self) { first = first - second }
    public static func == (first: Self, second: Self) -> Bool {
        return first.color == second.color && first.headroom == second.headroom
    }
}

extension AnyShapeStyle {
    public static func _apply(to type: inout _ShapeStyle_ShapeType) {}
}

extension BackgroundStyle {
    public static func _apply(to type: inout _ShapeStyle_ShapeType) {}
    public static func _makeView<Content: Shape>(
        view: _GraphValue<_ShapeView<Content, BackgroundStyle>>, inputs: _ViewInputs
    ) -> _ViewOutputs { return makeShapeDrawing(view, inputs) }
}

extension ForegroundStyle {
    public static func _apply(to type: inout _ShapeStyle_ShapeType) {}
    public static func _makeView<Content: Shape>(
        view: _GraphValue<_ShapeView<Content, ForegroundStyle>>, inputs: _ViewInputs
    ) -> _ViewOutputs { return makeShapeDrawing(view, inputs) }
}

extension HierarchicalShapeStyle {
    public static func _apply(to type: inout _ShapeStyle_ShapeType) {}
}

extension Material {
    public static func _apply(to type: inout _ShapeStyle_ShapeType) {}
    public static func _makeView<Content: Shape>(
        view: _GraphValue<_ShapeView<Content, Material>>, inputs: _ViewInputs
    ) -> _ViewOutputs { return makeShapeDrawing(view, inputs) }
}

extension SeparatorShapeStyle {
    public static func _apply(to type: inout _ShapeStyle_ShapeType) {}
    public static func _makeView<Content: Shape>(
        view: _GraphValue<_ShapeView<Content, SeparatorShapeStyle>>, inputs: _ViewInputs
    ) -> _ViewOutputs { return makeShapeDrawing(view, inputs) }
}

extension TintShapeStyle {
    public static func _apply(to type: inout _ShapeStyle_ShapeType) {}
}

extension ShapeStyle {
    public func _fillingContainerShape() -> some View { return ContainerRelativeShape().fill(self) }

    public static func legacyMakeShapeView<Content: Shape>(
        view: _GraphValue<_ShapeView<Content, Self>>, inputs: _ViewInputs
    ) -> _ViewOutputs { return makeShapeDrawing(view, inputs) }
}

extension Color {
    public static let _mainNamedBundle: Bundle? = .main
}

extension Material {
    /// The foreground color as it shows on top of a material, after a color table.
    public struct ForegroundStyle: ShapeStyle {
        private let matrix: _ColorMatrix
        private let maxColorComponent: Float
        private let preservesHue: Bool

        public static func colorMatrix(_ matrix: _ColorMatrix) -> Material.ForegroundStyle {
            return colorMatrix(matrix, backdropAware: false)
        }

        public static func colorMatrix(_ matrix: _ColorMatrix, backdropAware: Bool) -> Material.ForegroundStyle {
            return colorMatrix(matrix, backdropAware: backdropAware, maxColorComponent: 1, preservesHue: false)
        }

        /// Our painting can't read what lies behind, so the table acts on the foreground color in both cases.
        public static func colorMatrix(
            _ matrix: _ColorMatrix, backdropAware: Bool, maxColorComponent: Float, preservesHue: Bool
        ) -> Material.ForegroundStyle {
            return Self(matrix: matrix, maxColorComponent: maxColorComponent, preservesHue: preservesHue)
        }

        public func _apply(to shape: inout _ShapeStyle_Shape) {
            SwiftUI.ForegroundStyle()._apply(to: &shape)
            guard var color = shape.paint.color else { return }
            let old = [color.red, color.green, color.blue, color.opacity]
            var new = matrix.rows.map { row in
                zip(row, old).reduce(row[4]) { $0 + $1.0 * $1.1 }
            }
            let largest = max(new[0], new[1], new[2])
            if preservesHue && largest > maxColorComponent && largest > 0 {
                (0..<3).forEach { new[$0] *= maxColorComponent / largest }
            }
            (0..<3).forEach { new[$0] = max(0, min(maxColorComponent, new[$0])) }
            (color.red, color.green, color.blue, color.opacity) = (new[0], new[1], new[2], max(0, min(1, new[3])))
            shape.paint.color = color
        }
    }
}
