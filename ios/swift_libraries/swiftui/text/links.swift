// Shows links and rules that separate the contents of a stack.
//
// Used by program views and the layouts that hold them.
// Uses the environment's URL action and UIKit for the link's touch area.
//
// Main parts, in order: Link, its button, and Divider.

import CoreGraphics
import Foundation
import UIKit

@MainActor
@preconcurrency
public struct Link<Label: View>: View {
    private let destination: URL
    private let label: Label

    public init(destination: URL, @ViewBuilder label: () -> Label) {
        (self.destination, self.label) = (destination, label())
    }
    public var body: some View { LinkSurface(destination: destination, label: label) }
}

extension Link where Label == Text {
    nonisolated public init(_ titleKey: LocalizedStringKey, destination: URL) {
        self.destination = destination
        label = Text(titleKey)
    }
    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(_ title: Title, destination: URL) {
        self.destination = destination
        label = Text(title)
    }
}

private final class LinkButton: UIButton {
    var follow: (() -> Void)?

    @objc func activateLink() { follow?() }
}

private struct LinkSurface<Label: View>: View {
    let destination: URL
    let label: Label
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        onMain {
            let value = view.value
            var contentInputs = inputs
            if contentInputs.environment.textSettings.color == nil {
                contentInputs.environment.textSettings.color = .blue
            }
            let content = make(value.label, "link label", contentInputs)
            let node = inputs.node
            let button: LinkButton
            if let existing = node.kept["link button"] as? LinkButton {
                button = existing
            } else {
                button = LinkButton(frame: .zero)
                button.addTarget(button, action: #selector(LinkButton.activateLink), for: .touchUpInside)
                node.kept["link button"] = button
            }
            let action = inputs.environment.openURL
            button.follow = { action(value.destination) }
            button.isUserInteractionEnabled = inputs.environment.isEnabled
            button.accessibilityTraits = .link
            if let text = value.label as? Text {
                button.accessibilityLabel = text._resolveText(in: inputs.environment)
            } else {
                button.isAccessibilityElement = false
            }
            return content.gathering { parts in
                let whole = layered(parts, .center)
                return [
                    whole.placed { place, look, host, draw in
                        draw(place, look, host)
                        host.show(button, place.rectangle, look, inputs)
                    }
                ]
            }
        }
    }
}

nonisolated public struct Divider: View {
    public typealias Body = Never
    public init() {}

    public static func _makeView(view: _GraphValue<Divider>, inputs: _ViewInputs) -> _ViewOutputs {
        onMain {
            let line = inputs.node.kept["divider"] as? UIView ?? UIView()
            inputs.node.kept["divider"] = line
            line.isUserInteractionEnabled = false
            line.backgroundColor = UIColor.separator.resolvedColor(with: inputs.environment.traits)
            let thickness = inputs.environment.pixelLength
            let isVertical = inputs.around.axis == .horizontal
            let item = Item.showing(line, inputs) { offer in
                if isVertical { return CGSize(width: thickness, height: offer.height ?? 10) }
                return CGSize(width: offer.width ?? 10, height: thickness)
            }
            return _ViewOutputs(items: { [item] })
        }
    }
}
