// The UIKit views that hold a screen's parts and keep them in place, in order and on the move.
//
// Used by `UIHostingController` for a whole screen, and by views that hold a group of their own: a
// clipped or faded one, or the inside of a scrolled one. Uses `Movement` for places on their way.
//
// Main parts, in order: `PartsView`, `HostingView`, `Spot`, where a view last was, and groups.

import QuartzCore
import UIKit

/// Shows the parts of one layout, each a view of UIKit's straight inside this one.
class PartsView: UIView {
    private var shown: [UIView] = []
    private var movements: [ObjectIdentifier: Movement<CGRect.AnimatableData>] = [:]
    /// Where touches mean something to a view of SwiftUI's, the topmost last.
    var touchAreas: [TouchArea] = []

    /// Runs `place`, which shows every part, then takes away those it no longer showed.
    func arrange(_ place: () -> Void) {
        let before = shown
        shown = []
        touchAreas = []
        place()
        let now = Set(shown.map { ObjectIdentifier($0) })
        for view in before where !now.contains(ObjectIdentifier(view)) {
            movements[ObjectIdentifier(view)]?.finish()
            movements[ObjectIdentifier(view)] = nil
            if view.superview === self { view.removeFromSuperview() }
        }
        for (index, view) in shown.enumerated() where subviews.count <= index || subviews[index] !== view {
            insertSubview(view, at: index)
        }
    }

    func show(_ view: UIView, _ rectangle: CGRect, _ look: Look, _ inputs: _ViewInputs) {
        let rectangle = moved(view, onPixels(look.real(rectangle)), inputs)
        let center = CGPoint(
            x: rectangle.origin.x + rectangle.size.width / 2, y: rectangle.origin.y + rectangle.size.height / 2)
        if view.bounds.size != rectangle.size {
            view.bounds = CGRect(origin: view.bounds.origin, size: rectangle.size)
        }
        if view.center != center { view.center = center }
        let transform = PartsView.transform(look.transform, around: center)
        if !CATransform3DEqualToTransform(view.layer.transform, transform) { view.layer.transform = transform }
        if view.alpha != CGFloat(look.opacity) { view.alpha = CGFloat(look.opacity) }
        if !look.isTouchable { view.isUserInteractionEnabled = false }
        // In the right order only later, but it must be somewhere for those that ask where they are.
        if view.superview !== self { addSubview(view) }
        shown.append(view)
    }

    /// Has what `work` shows lie behind all that was shown after the first `count` views.
    func behind(_ count: Int, _ work: () -> Void) {
        let (views, areas) = (shown.count, touchAreas.count)
        work()
        let late = shown[views...]
        shown.removeSubrange(views...)
        shown.insert(contentsOf: late, at: min(count, shown.count))
        let lateAreas = touchAreas[areas...]
        touchAreas.removeSubrange(areas...)
        touchAreas.insert(contentsOf: lateAreas, at: 0)
    }

    /// How many views are shown so far in this layout.
    var shownCount: Int { return shown.count }

    /// Where a view is on its way from its last place to `rectangle`.
    private func moved(_ view: UIView, _ rectangle: CGRect, _ inputs: _ViewInputs) -> CGRect {
        let updates = inputs.node.updates
        guard let movement = movements[ObjectIdentifier(view)] else {
            movements[ObjectIdentifier(view)] = Movement(rectangle.animatableData)
            return rectangle
        }
        movement.go(to: rectangle.animatableData, inputs.transaction, inputs.environment, at: updates.now)
        guard movement.isMoving else { return rectangle }
        var shown = rectangle
        shown.animatableData = movement.value(at: updates.now)
        if movement.isMoving { updates.keepMoving() }
        return shown
    }

    /// Edges between two pixels would look blurred.
    private func onPixels(_ rectangle: CGRect) -> CGRect {
        let scale = UIScreen.main.scale
        func round(_ value: CGFloat) -> CGFloat { return (value * scale).rounded() / scale }
        let (left, top) = (round(rectangle.origin.x), round(rectangle.origin.y))
        return CGRect(
            x: left, y: top, width: round(rectangle.origin.x + rectangle.size.width) - left,
            height: round(rectangle.origin.y + rectangle.size.height) - top)
    }

    /// The same transform for a layer, which does it around its own center.
    private static func transform(_ transform: CATransform3D, around center: CGPoint) -> CATransform3D {
        guard !CATransform3DIsIdentity(transform) else { return transform }
        let there = CATransform3DMakeTranslation(center.x, center.y, 0)
        let back = CATransform3DMakeTranslation(-center.x, -center.y, 0)
        return CATransform3DConcat(CATransform3DConcat(there, transform), back)
    }
}

/// A place on the screen where a view wants to know of touches.
struct TouchArea {
    let node: Node
    /// Whether a place, in the view that holds the parts, belongs to it.
    let contains: (CGPoint) -> Bool
}

/// The view of a whole screen.
final class HostingView: PartsView {
    let updates = Updates()
    /// The parts to show, asked anew for each layout.
    var items: () -> [Item] = { [] }
    var direction = LayoutDirection.leftToRight
    weak var controller: UIViewController?
    private var laidOutSize: CGSize?
    private var isArranging = false

    override init(frame: CGRect) {
        super.init(frame: frame)
        updates.host = self
        updates.arrange = { [weak self] in self?.arrangeAll() }
    }

    required init?(coder: NSCoder) { fatalError("a hosting view is never read from a file") }

    override func layoutSubviews() {
        super.layoutSubviews()
        if laidOutSize != bounds.size {
            arrangeAll()
            updates.finish()
        }
    }

    private func arrangeAll() {
        guard !isArranging, bounds.size != .zero else { return }
        isArranging = true
        defer { isArranging = false }
        laidOutSize = bounds.size
        updates.arranging {
            arrange {
                let whole = layered(items(), .center)
                whole.place(
                    aligned(whole, ProposedViewSize(bounds.size), in: bounds, .center),
                    Look().turned(direction, in: bounds), self)
            }
        }
    }
}

/// Where a view was last put, for those that ask later or from elsewhere.
final class Spot {
    /// The named places around it.
    let spaces: [AnyHashable: Spot]
    private(set) var rectangle = CGRect.zero
    private(set) var isKnown = false
    private var transform = CATransform3DIdentity
    private weak var view: PartsView?
    /// Whether somebody asked where it lies, not only for its size.
    var isWatched = false
    /// The part of its room that is on the screen, if it is a scrolled one.
    var visiblePart: (() -> CGRect)?

    init(_ spaces: [AnyHashable: Spot] = [:]) { self.spaces = spaces }

    func note(_ rectangle: CGRect, _ look: Look, _ view: PartsView) {
        self.rectangle = look.real(rectangle)
        self.view = view
        transform = look.transform
        isKnown = true
    }

    var visible: CGRect { return visiblePart?() ?? CGRect(origin: .zero, size: rectangle.size) }
    var safeAreaInsets: EdgeInsets { return EdgeInsets() }

    /// A rectangle seen from this place's corner, as the whole screen sees it.
    func onScreen(_ part: CGRect) -> CGRect {
        var part = part.moved(rectangle.origin.x, rectangle.origin.y)
        if !CATransform3DIsIdentity(transform) { part = part.moved(by: ProjectionTransform(transform)) }
        return view?.convert(part, to: nil) ?? part
    }

    /// A rectangle of the whole screen, as seen from this place's corner.
    func inside(_ part: CGRect) -> CGRect {
        var part = view?.convert(part, from: nil) ?? part
        if !CATransform3DIsIdentity(transform) {
            part = part.moved(by: ProjectionTransform(transform).inverted())
        }
        return part.moved(-rectangle.origin.x, -rectangle.origin.y)
    }
}

/// Puts a part into a view of its own, for what can only be done to a whole group at once.
func grouped(_ item: Item, _ inputs: _ViewInputs, _ name: String, _ dress: @escaping (PartsView) -> Void) -> Item {
    let group = inputs.node.kept[name] as? PartsView ?? PartsView()
    inputs.node.kept[name] = group
    return item.placed { whole, look, host, place in
        host.show(group, whole.rectangle, look, inputs)
        dress(group)
        let inside = CGRect(origin: .zero, size: whole.rectangle.size)
        group.arrange {
            place(Place(inside, whole.offer), Look().turned(inputs.environment.layoutDirection, in: inside), group)
        }
    }
}
