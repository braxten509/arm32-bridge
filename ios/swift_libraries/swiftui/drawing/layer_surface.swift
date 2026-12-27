// Hosts a Core Animation layer inside a SwiftUI view.
//
// Used by views that paint into a layer supplied by their caller.
// Uses UIKit for placement and Core Animation for layer sizing.
//
// Main parts, in order: the layer host and the SwiftUI entry points.

import CoreGraphics
import Foundation
import QuartzCore
import UIKit

private final class LayerSurface: UIView {
    let drawing: CALayer

    init(drawing: CALayer) {
        self.drawing = drawing
        super.init(frame: .zero)
        layer.addSublayer(drawing)
    }

    required init?(coder: NSCoder) { fatalError("A layer surface is made from its layer") }

    override func layoutSubviews() {
        super.layoutSubviews()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        drawing.frame = bounds
        CATransaction.commit()
    }
}

nonisolated public struct _CALayerView<LayerType: CALayer>: View {
    public var update: (LayerType) -> Void
    public typealias Body = Never

    nonisolated public init(type: LayerType.Type, onUpdate update: @escaping (LayerType) -> Void) {
        self.update = update
    }

    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let host: LayerSurface
            if let kept = inputs.node.kept["layer surface"] as? LayerSurface {
                host = kept
            } else {
                let type: NSObject.Type = LayerType.self
                let selector = NSSelectorFromString("layer")
                guard let drawing = type.perform(selector)?.takeUnretainedValue() as? LayerType else { return .none }
                host = LayerSurface(drawing: drawing)
                inputs.node.kept["layer surface"] = host
            }
            if let drawing = host.drawing as? LayerType {
                inputs.node.reading { view.value.update(drawing) }
            }
            return _ViewOutputs { [.showing(host, inputs) { $0.replacingUnspecifiedDimensions() }] }
        }
    }
}

extension _CALayerView where LayerType == CALayer {
    nonisolated public init(onUpdate update: @escaping (CALayer) -> Void) {
        self.init(type: CALayer.self, onUpdate: update)
    }
}
