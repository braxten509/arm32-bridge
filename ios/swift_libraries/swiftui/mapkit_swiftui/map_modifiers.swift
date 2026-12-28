// What changes map content: its color, strokes, titles, tag and level.
//
// Used by programs that style their markers and shapes.
// Uses the elements of `map_elements.swift`.
//
// Main parts, in order: the modifier protocol, modified content, and the modifiers.

import Foundation
@_spi(Kits) import SwiftUI

public protocol _MapContentModifier {
    associatedtype Body: _MapContentModifier
    var body: Self.Body { get }
    static func _makeMapContent(
        modifier: _GraphValue<Self>, inputs: _MapContentInputs,
        body: @escaping (_MapContentInputs) -> _MapContentOutputs
    ) -> _MapContentOutputs
    static func _mapContentCount(
        inputs: _MapContentInputs, body: @escaping (_MapContentInputs) -> Int?
    ) -> Int?
}

extension _MapContentModifier {
    public static func _makeMapContent(
        modifier: _GraphValue<Self>, inputs: _MapContentInputs,
        body: @escaping (_MapContentInputs) -> _MapContentOutputs
    ) -> _MapContentOutputs {
        return body(inputs)
    }

    public static func _mapContentCount(
        inputs: _MapContentInputs, body: @escaping (_MapContentInputs) -> Int?
    ) -> Int? {
        return body(inputs)
    }
}

extension Never: _MapContentModifier {}

/// A change to every element below it.
struct ElementChange: _MapContentModifier {
    let change: (inout MapElement) -> Void

    var body: Never { return fatalError("A change of map content has no body") }
}

/// Applies `modifier` to `elements`, or what it is made of.
private func applied<Modifier: _MapContentModifier>(_ modifier: Modifier, _ elements: [MapElement]) -> [MapElement] {
    if let own = modifier as? ElementChange {
        return elements.map { element in
            var element = element
            own.change(&element)
            return element
        }
    }
    if Modifier.Body.self == Never.self { return elements }
    return applied(modifier.body, elements)
}

extension ModifiedContent: MapContent where Content: MapContent, Modifier: _MapContentModifier {
    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<ModifiedContent<Content, Modifier>>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        let value = content.kitValue
        return _MapContentOutputs(elements: applied(value.modifier, mapElements(value.content)))
    }

    @MainActor @preconcurrency public static func _mapContentCount(inputs: _MapContentInputs) -> Int? {
        return nil
    }
}

extension ModifiedContent: MapLeaf where Content: MapContent, Modifier: _MapContentModifier {
    var elements: [MapElement] { return applied(modifier, mapElements(content)) }
}

extension ModifiedContent: DynamicMapContent where Content: DynamicMapContent, Modifier: _MapContentModifier {
    public var data: Content.Data { return content.data }
}

extension MapContent {
    @usableFromInline
    @MainActor @preconcurrency internal func modifier<M: _MapContentModifier>(
        _ modifier: M
    ) -> ModifiedContent<Self, M> {
        return ModifiedContent(content: self, modifier: modifier)
    }

    private func changing(_ change: @escaping (inout MapElement) -> Void) -> ModifiedContent<Self, ElementChange> {
        return modifier(ElementChange(change: change))
    }

    @MainActor @preconcurrency public func tint<S: ShapeStyle>(_ tint: S) -> some MapContent {
        let style = AnyShapeStyle(tint)
        let color = tint as? Color
        return changing { element in
            element.tint = element.tint ?? style
            element.tintColor = element.tintColor ?? color
        }
    }

    @MainActor @preconcurrency public func annotationTitles(_ visibility: Visibility) -> some MapContent {
        return changing { $0.titles = visibility }
    }

    @MainActor @preconcurrency public func annotationSubtitles(_ visibility: Visibility) -> some MapContent {
        return changing { $0.subtitles = visibility }
    }

    @MainActor @preconcurrency public func tag<V: Hashable>(_ tag: V) -> some MapContent {
        return changing { $0.tag = AnyHashable(tag) }
    }

    @MainActor @preconcurrency public func mapItemDetailSelectionAccessory(
        _ style: MapItemDetailSelectionAccessoryStyle? = .automatic
    ) -> some MapContent {
        return changing { $0.detail = style }
    }

    @MainActor @preconcurrency public func stroke(
        _ content: some ShapeStyle, lineWidth: CGFloat = 1
    ) -> some MapContent {
        let color = content as? Color
        return changing { element in
            element.strokeColor = color ?? .accentColor
            element.strokeStyle = StrokeStyle(lineWidth: lineWidth)
        }
    }

    @MainActor @preconcurrency public func stroke(lineWidth: CGFloat = 1) -> some MapContent {
        return changing { element in
            element.strokeColor = element.strokeColor ?? .accentColor
            element.strokeStyle = StrokeStyle(lineWidth: lineWidth)
        }
    }

    @MainActor @preconcurrency public func stroke(
        _ content: some ShapeStyle, style: StrokeStyle
    ) -> some MapContent {
        let color = content as? Color
        return changing { element in
            element.strokeColor = color ?? .accentColor
            element.strokeStyle = style
        }
    }

    @MainActor @preconcurrency public func strokeStyle(style: StrokeStyle) -> some MapContent {
        return changing { $0.strokeStyle = style }
    }

    @MainActor @preconcurrency public func foregroundStyle(_ content: some ShapeStyle) -> some MapContent {
        let style = AnyShapeStyle(content)
        let color = content as? Color
        return changing { element in
            element.fill = color
            element.tint = style
            element.tintColor = color
        }
    }

    @MainActor @preconcurrency public func mapOverlayLevel(level: MKOverlayLevel) -> some MapContent {
        return changing { $0.level = level }
    }
}
