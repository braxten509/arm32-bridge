// Carries a picture on past its edges, and turns views around for languages that run from right to left.
//
// Used by programs. Uses the room that nothing of the device covers, and pictures of a view's own layers.
//
// Main parts, in order: the mirrored and blurred surroundings, turning by language, and the modifiers.

import CoreGraphics
import QuartzCore
import UIKit

/// Shows mirrored pictures of a view around it.
private final class MirroredEdges: UIView {
    /// The view whose picture it is.
    weak var source: UIView?
    /// Where the view itself lies in this one.
    var middle = CGRect.zero {
        didSet { if middle != oldValue { setNeedsLayout() } }
    }
    private let pieces = (0..<8).map { _ in CALayer() }

    override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        isUserInteractionEnabled = false
        for piece in pieces { layer.addSublayer(piece) }
        layer.filters = [layerFilter("gaussianBlur", ["inputRadius": 10])].compactMap { $0 }
    }

    required init?(coder: NSCoder) { fatalError("it is never read from a file") }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard let source, middle.size.width > 0, middle.size.height > 0 else { return }
        let picture = UIGraphicsImageRenderer(size: middle.size).image { source.layer.render(in: $0.cgContext) }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        var next = 0
        for row in -1...1 {
            for column in -1...1 where (row, column) != (0, 0) {
                let piece = pieces[next]
                next += 1
                piece.contents = picture.cgImage
                piece.bounds = CGRect(origin: .zero, size: middle.size)
                piece.position = CGPoint(
                    x: middle.left + middle.size.width * (CGFloat(column) + 0.5),
                    y: middle.top + middle.size.height * (CGFloat(row) + 0.5))
                piece.transform = CATransform3DMakeScale(column == 0 ? 1 : -1, row == 0 ? 1 : -1, 1)
            }
        }
        CATransaction.commit()
    }
}

private struct BackgroundExtension: ViewModifier {
    let isEnabled: Bool
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<BackgroundExtension>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let made = body(_Graph(), inputs)
        guard modifier.value.isEnabled else { return made }
        return onMain {
            let edges = inputs.node.kept["mirrored edges"] as? MirroredEdges ?? MirroredEdges()
            inputs.node.kept["mirrored edges"] = edges
            return made.gathering { items in
                guard !items.isEmpty else { return [] }
                let whole = grouped(layered(items, .center), inputs, "extended view") { edges.source = $0 }
                return [
                    whole.placed { place, look, host, put in
                        if let room = look.room, room.outer != place.rectangle {
                            host.show(edges, room.outer, look, inputs)
                            edges.middle = place.rectangle.moved(-room.outer.left, -room.outer.top)
                            edges.setNeedsLayout()
                        }
                        put(place, look, host)
                    }
                ]
            }
        }
    }
}

@frozen
nonisolated public struct _LayoutDirectionBehaviorEffect: ViewModifier {
    public var behavior: LayoutDirectionBehavior
    public typealias Body = Never
    @inlinable
    nonisolated public init(behavior: LayoutDirectionBehavior) { self.behavior = behavior }

    public static func _makeView(
        modifier: _GraphValue<_LayoutDirectionBehaviorEffect>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        var isTurned = false
        if case let .mirrors(direction) = modifier.value.behavior {
            isTurned = inputs.environment.layoutDirection == direction
        }
        let effect = _ScaleEffect(scale: CGSize(width: isTurned ? -1 : 1, height: 1), anchor: .center)
        return _ScaleEffect._makeView(modifier: _GraphValue(effect), inputs: inputs, body: body)
    }
}

extension View {
    @MainActor
    @preconcurrency
    public func backgroundExtensionEffect() -> some View { return backgroundExtensionEffect(isEnabled: true) }
    @MainActor
    @preconcurrency
    public func backgroundExtensionEffect(isEnabled: Bool) -> some View {
        return modifier(BackgroundExtension(isEnabled: isEnabled))
    }

    nonisolated public func layoutDirectionBehavior(_ behavior: LayoutDirectionBehavior) -> some View {
        return modifier(_LayoutDirectionBehaviorEffect(behavior: behavior))
    }

    /// Keeps clear of the window's own controls in its corners; a phone has none there.
    nonisolated public func containerCornerOffset(_ edges: Edge.Set, sizeToFit: Bool = false) -> some View {
        return modifier(EmptyModifier())
    }
}
