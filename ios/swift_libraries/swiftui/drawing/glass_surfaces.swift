// Combines glass outlines into shared backdrop surfaces.
//
// Used inside glass effect containers.
// Uses the placed outlines, UIKit blur, and Core Animation masks.
//
// Main parts, in order: glass registrations, backdrop masks, and placement.

import CoreGraphics
import QuartzCore
import UIKit

struct GlassUnionID: Hashable {
    let namespace: Namespace.ID
    let value: AnyHashable
}

struct GlassUnionKey: EnvironmentKey { static let defaultValue: GlassUnionID? = nil }
struct GlassRegistryKey: EnvironmentKey { static let defaultValue: GlassRegistry? = nil }

final class GlassRegistry {
    struct Surface {
        let glass: Glass
        let union: GlassUnionID?
        let path: Path
        let isPressed: Bool
    }

    weak var host: PartsView?
    var surfaces: [Int: Surface] = [:]
    private var backdrops: [GlassBackdrop] = []
    var spacing: CGFloat

    init(_ spacing: CGFloat?) { self.spacing = max(0, spacing ?? 12) }

    func place(
        _ path: Path, from part: PartsView, glass: Glass, union: GlassUnionID?, pressed: Bool, node: Node
    ) {
        guard let host else { return }
        let origin = part.convert(.zero as CGPoint, to: host)
        let horizontal = part.convert(CGPoint(x: 1, y: 0), to: host)
        let vertical = part.convert(CGPoint(x: 0, y: 1), to: host)
        let mapping = CGAffineTransform(
            a: horizontal.x - origin.x, b: horizontal.y - origin.y,
            c: vertical.x - origin.x, d: vertical.y - origin.y, tx: origin.x, ty: origin.y)
        surfaces[node.number] = Surface(glass: glass, union: union, path: path.applying(mapping), isPressed: pressed)
    }

    func draw(_ environment: EnvironmentValues) {
        guard let host else { return }
        var groups: [[Surface]] = []
        for surface in surfaces.sorted(by: { $0.key < $1.key }).map(\.value) {
            let choices = groups.indices.filter { index in
                groups[index].contains { other in
                    if let union = surface.union { return union == other.union }
                    return other.union == nil && matches(surface, other)
                }
            }
            var group = [surface]
            for index in choices.reversed() { group += groups.remove(at: index) }
            groups.append(group)
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        for (index, group) in groups.enumerated() {
            let backdrop: GlassBackdrop
            if index < backdrops.count {
                backdrop = backdrops[index]
            } else {
                backdrop = GlassBackdrop()
                backdrops.append(backdrop)
                host.insertSubview(backdrop.view, at: 0)
            }
            backdrop.update(group, frame: host.bounds, spacing: spacing, environment: environment)
        }
        while backdrops.count > groups.count { backdrops.removeLast().view.removeFromSuperview() }
    }

    private func matches(_ left: Surface, _ right: Surface) -> Bool {
        guard left.glass.kind == right.glass.kind, left.glass.color == right.glass.color else { return false }
        let first = left.path.boundingRect
        let second = right.path.boundingRect
        let horizontal = max(0, max(first.left, second.left) - min(first.right, second.right))
        let vertical = max(0, max(first.top, second.top) - min(first.bottom, second.bottom))
        return horizontal * horizontal + vertical * vertical <= spacing * spacing
    }
}

private final class GlassBackdrop {
    let view = UIVisualEffectView(effect: nil)
    private let outline = CAShapeLayer()
    private let edges = CAShapeLayer()
    private let highlights = CAShapeLayer()
    private var style: UIBlurEffect.Style?

    init() {
        view.isUserInteractionEnabled = false
        view.layer.mask = outline
        view.contentView.layer.addSublayer(edges)
        view.contentView.layer.addSublayer(highlights)
    }

    func update(_ group: [GlassRegistry.Surface], frame: CGRect, spacing: CGFloat, environment: EnvironmentValues) {
        guard let first = group.first else { return }
        let paint = (first.glass.kind == .clear ? Material.ultraThin : Material.thin).paint(in: environment)
        if paint.material != style {
            style = paint.material
            view.effect = style.map { UIBlurEffect(style: $0) }
        }
        view.frame = frame
        let shape = group.enumerated().reduce(Path()) { accumulated, entry in
            let connected = group.prefix(entry.offset).reduce(entry.element.path) { joined, other in
                let link = bridge(entry.element.path.boundingRect, other.path.boundingRect, spacing: spacing)
                return link.isEmpty ? joined : joined.union(link)
            }
            return accumulated.isEmpty ? connected : accumulated.union(connected)
        }
        outline.frame = view.bounds
        outline.path = shape.cgPath
        edges.frame = view.bounds
        edges.path = shape.cgPath
        edges.fillColor = first.glass.color?.opacity(0.35).resolve(in: environment).cgColor
        edges.strokeColor = Color.white.opacity(0.32).resolve(in: environment).cgColor
        edges.lineWidth = 1
        let pressed = CGMutablePath()
        for surface in group where surface.isPressed { pressed.addPath(surface.path.cgPath) }
        highlights.frame = view.bounds
        highlights.path = pressed
        highlights.fillColor = Color.white.opacity(0.22).resolve(in: environment).cgColor
    }

    private func bridge(_ first: CGRect, _ second: CGRect, spacing: CGFloat) -> Path {
        func horizontalBridge(_ left: CGRect, _ right: CGRect) -> Path {
            let gap = right.left - left.right
            let top = max(left.top, right.top)
            let overlap = min(left.bottom, right.bottom) - top
            guard gap >= 0, gap <= spacing, overlap > 0 else { return Path() }
            let radius = min(overlap / 4, spacing / 2)
            let connector = CGRect(left.right - radius, top + radius, gap + 2 * radius, overlap - 2 * radius)
            return Path(roundedRect: connector, cornerRadius: radius)
        }
        let horizontal = first.left < second.left ? horizontalBridge(first, second) : horizontalBridge(second, first)
        if !horizontal.isEmpty { return horizontal }
        let transpose = CGAffineTransform(a: 0, b: 1, c: 1, d: 0, tx: 0, ty: 0)
        let upper = CGRect(first.top, first.left, first.size.height, first.size.width)
        let lower = CGRect(second.top, second.left, second.size.height, second.size.width)
        return (upper.left < lower.left ? horizontalBridge(upper, lower) : horizontalBridge(lower, upper))
            .applying(transpose)
    }
}

nonisolated struct GlassContainerModifier: ViewModifier {
    let spacing: CGFloat?
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let registry = inputs.node.kept["glass registry"] as? GlassRegistry ?? GlassRegistry(modifier.value.spacing)
        inputs.node.kept["glass registry"] = registry
        registry.spacing = max(0, modifier.value.spacing ?? 12)
        var inside = inputs
        inside.environment[GlassRegistryKey.self] = registry
        return body(_Graph(), inside).gathering { items in
            guard !items.isEmpty else { return [] }
            return [grouped(layered(items, .center), inputs, "glass surfaces") { view in
                registry.host = view
                registry.surfaces.removeAll(keepingCapacity: true)
                inputs.node.updates.watch(inputs.node) { registry.draw(inputs.environment) }
            }]
        }
    }
}

nonisolated struct GlassPlacement<Outline: Shape>: ViewModifier {
    let glass: Glass
    let outline: Outline
    let registry: GlassRegistry
    let union: GlassUnionID?
    let isPressed: Bool
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let outline = moved(value.outline, inputs, "glass outline")
        return body(_Graph(), inputs).gathering { items in
            guard !items.isEmpty else { return [] }
            return [layered(items, .center).placed { place, look, host, put in
                let path = outline.path(in: look.real(place.rectangle))
                value.registry.place(path, from: host, glass: value.glass, union: value.union,
                                     pressed: value.isPressed, node: inputs.node)
                put(place, look, host)
            }]
        }
    }
}
