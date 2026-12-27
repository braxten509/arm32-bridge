// What a hover effect does to a view's look. An iPhone has no pointer to show it, so nothing changes.
//
// Used by programs' own hover effects.
// Uses the graph values that hover effects are made with.
//
// Main parts, in order: the protocol, joined effects, and the changes an effect may name.

import CoreGraphics

public struct _HoverEffectContentInputs {}
public struct _HoverEffectContentOutputs {}

public protocol HoverEffectContent {
    static func _makeHoverEffectContent(
        effect: _GraphValue<Self>, inputs: _HoverEffectContentInputs,
        body: @escaping (_HoverEffectContentInputs) -> _HoverEffectContentOutputs
    ) -> _HoverEffectContentOutputs
}

public struct EmptyHoverEffectContent: HoverEffectContent {
    public static func _makeHoverEffectContent(
        effect: _GraphValue<EmptyHoverEffectContent>, inputs: _HoverEffectContentInputs,
        body: @escaping (_HoverEffectContentInputs) -> _HoverEffectContentOutputs
    ) -> _HoverEffectContentOutputs {
        return body(inputs)
    }
}

extension ModifiedContent: HoverEffectContent where Content: HoverEffectContent, Modifier: HoverEffectContent {
    public static func _makeHoverEffectContent(
        effect: _GraphValue<ModifiedContent<Content, Modifier>>, inputs: _HoverEffectContentInputs,
        body: @escaping (_HoverEffectContentInputs) -> _HoverEffectContentOutputs
    ) -> _HoverEffectContentOutputs {
        let pair = effect.value
        return Content._makeHoverEffectContent(effect: _GraphValue(pair.content), inputs: inputs) { inputs in
            Modifier._makeHoverEffectContent(effect: _GraphValue(pair.modifier), inputs: inputs, body: body)
        }
    }
}

extension ModifiedContent: CustomHoverEffect where Content: CustomHoverEffect, Modifier: CustomHoverEffect {
    public static func _makeCustomHoverEffect(
        effect: _GraphValue<ModifiedContent<Content, Modifier>>, inputs: _CustomHoverEffectInputs,
        body: @escaping (_CustomHoverEffectInputs) -> _CustomHoverEffectOutputs
    ) -> _CustomHoverEffectOutputs {
        let pair = effect.value
        return Content._makeCustomHoverEffect(effect: _GraphValue(pair.content), inputs: inputs) { inputs in
            Modifier._makeCustomHoverEffect(effect: _GraphValue(pair.modifier), inputs: inputs, body: body)
        }
    }
}

extension HoverEffectContent {
    private func unchanged() -> ModifiedContent<Self, EmptyHoverEffectContent> {
        return ModifiedContent(content: self, modifier: EmptyHoverEffectContent())
    }

    public func clipShape<S: Shape>(_ shape: S, style: FillStyle = FillStyle()) -> some HoverEffectContent {
        return unchanged()
    }

    public func offset(_ offset: CGSize) -> some HoverEffectContent { return unchanged() }
    public func offset(x: CGFloat = 0, y: CGFloat = 0) -> some HoverEffectContent { return unchanged() }

    public func rotationEffect(_ angle: Angle, anchor: UnitPoint = .center) -> some HoverEffectContent {
        return unchanged()
    }

    public func scaleEffect(_ scale: CGSize, anchor: UnitPoint = .center) -> some HoverEffectContent {
        return unchanged()
    }

    public func scaleEffect(_ scale: CGFloat, anchor: UnitPoint = .center) -> some HoverEffectContent {
        return unchanged()
    }

    public func scaleEffect(
        x: CGFloat = 1.0, y: CGFloat = 1.0, anchor: UnitPoint = .center
    ) -> some HoverEffectContent {
        return unchanged()
    }

    public func transformEffect(_ transform: CGAffineTransform) -> some HoverEffectContent { return unchanged() }

    public func animation(
        _ animation: Animation?, body: (EmptyHoverEffectContent) -> some HoverEffectContent
    ) -> some HoverEffectContent {
        return unchanged()
    }

    public func opacity(_ opacity: Double) -> some HoverEffectContent { return unchanged() }
}
