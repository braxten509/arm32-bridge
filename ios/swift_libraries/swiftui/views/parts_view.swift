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
    private var originalInteraction: [ObjectIdentifier: Bool] = [:]
    private var movements: [ObjectIdentifier: Movement<CGRect.AnimatableData>] = [:]
    /// Where touches mean something to a view of SwiftUI's, the topmost last.
    var touchAreas: [TouchArea] = []

    let touchDelivery = TouchDelivery()

    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let found = super.hitTest(point, with: event)
        guard isUserInteractionEnabled, !isHidden, alpha > 0 else { return nil }
        if let found, found !== self, found.isUserInteractionEnabled { return found }
        if touchAreas.reversed().contains(where: { !$0.node.isGone && $0.contains(point) }) { return self }
        return found
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        touchDelivery.update(touches, phase: .began, event: event, in: self)
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        touchDelivery.update(touches, phase: .moved, event: event, in: self)
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        touchDelivery.update(touches, phase: .ended, event: event, in: self)
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        touchDelivery.update(touches, phase: .cancelled, event: event, in: self)
    }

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
            if let enabled = originalInteraction.removeValue(forKey: ObjectIdentifier(view)) {
                view.isUserInteractionEnabled = enabled
            }
            if view.superview === self { view.removeFromSuperview() }
        }
        for (index, view) in shown.enumerated() where subviews.count <= index || subviews[index] !== view {
            insertSubview(view, at: index)
        }
    }

    func show(_ view: UIView, _ rectangle: CGRect, _ look: Look, _ inputs: _ViewInputs) {
        let rectangle = moved(view, onPixels(look.real(rectangle), inputs.environment.displayScale), inputs)
        let center = CGPoint(
            x: rectangle.origin.x + rectangle.size.width / 2, y: rectangle.origin.y + rectangle.size.height / 2)
        if view.bounds.size != rectangle.size {
            view.bounds = CGRect(origin: view.bounds.origin, size: rectangle.size)
        }
        if view.center != center { view.center = center }
        let transform = PartsView.transform(look.transform, around: center)
        if !CATransform3DEqualToTransform(view.layer.transform, transform) { view.layer.transform = transform }
        if view.alpha != CGFloat(look.opacity) { view.alpha = CGFloat(look.opacity) }
        let identifier = ObjectIdentifier(view)
        if !look.isTouchable {
            if originalInteraction[identifier] == nil {
                originalInteraction[identifier] = view.isUserInteractionEnabled
            }
            view.isUserInteractionEnabled = false
        } else if let enabled = originalInteraction.removeValue(forKey: identifier) {
            view.isUserInteractionEnabled = enabled
        }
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
    private func onPixels(_ rectangle: CGRect, _ pixels: CGFloat) -> CGRect {
        // The scale being drawn for: an image renderer's may differ from the screen's.
        let scale = pixels > 0 ? pixels : UIScreen.main.scale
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

/// The view of a whole screen.
final class HostingView: PartsView {
    let updates = Updates()
    /// The parts to show, asked anew for each layout.
    var items: () -> [Item] = { [] }
    var direction = LayoutDirection.leftToRight
    var usesContainerSafeArea = true {
        didSet { updates.arrangeSoon() }
    }
    var measuresIntrinsicSize = false
    var didArrange: (() -> Void)?
    var shortcuts: () -> [InstalledShortcut] = { [] }

    override var canBecomeFirstResponder: Bool { return !shortcuts().isEmpty }
    override var keyCommands: [UIKeyCommand]? { return shortcutCommands(shortcuts()) }

    weak var controller: UIViewController?
    /// The highest node of what it shows.
    weak var top: Node?
    private var wasInWindow = false
    private var laidOutSize: CGSize?
    private var isArranging = false

    override init(frame: CGRect) {
        super.init(frame: frame)
        isMultipleTouchEnabled = true
        updates.host = self
        updates.arrange = { [weak self] in self?.arrangeAll() }
    }

    required init?(coder: NSCoder) { fatalError("a hosting view is never read from a file") }

    override func layoutSubviews() {
        super.layoutSubviews()
        if laidOutSize != bounds.size {
            updates.arrangeNow { arrangeAll() }
        }
    }

    override var intrinsicContentSize: CGSize {
        guard measuresIntrinsicSize else { return super.intrinsicContentSize }
        return layered(items(), .center).size(.unspecified)
    }

    /// Whether it was on the screen and is not now. One that never was works as if it were there.
    var isAway: Bool { return wasInWindow && window == nil }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { wasInWindow = true }
        // It may go to another place in the same turn, which nobody hears of.
        if isAway != updates.isAsleep { updates.lookSoon() }
    }

    override func safeAreaInsetsDidChange() {
        super.safeAreaInsetsDidChange()
        updates.arrangeSoon()
    }

    /// Whether it has a place on the screen, or is getting one, and not only been asked for its size.
    var isLaidOut: Bool { return laidOutSize != nil }

    /// The room that nothing of the device covers.
    var safeSize: CGSize {
        guard isLaidOut else { return .zero }
        return CGSize(
            width: bounds.size.width - safeAreaInsets.left - safeAreaInsets.right,
            height: bounds.size.height - safeAreaInsets.top - safeAreaInsets.bottom)
    }

    private func arrangeAll() {
        guard !isArranging, bounds.size != .zero else { return }
        isArranging = true
        defer { isArranging = false }
        laidOutSize = bounds.size
        updates.arranging {
            arrange {
                let (whole, covered) = (layered(items(), .center), usesContainerSafeArea ? safeAreaInsets : .zero)
                let free = CGRect(
                    covered.left, covered.top, bounds.size.width - covered.left - covered.right,
                    bounds.size.height - covered.top - covered.bottom)
                var look = Look()
                if free != bounds { look.room = SafeRoom(inner: free, outer: bounds) }
                whole.place(
                    aligned(whole, ProposedViewSize(free.size), in: free, .center), look.turned(direction, in: bounds),
                    self)
            }
        }
        didArrange?()
    }
}

/// Where a view was last put, for those that ask later or from elsewhere.
final class Spot {
    /// The named places around it.
    let spaces: [AnyHashable: Spot]
    private(set) var rectangle = CGRect.zero
    private(set) var isKnown = false
    /// How far it lies from the end of all room, on the sides where it reaches what is covered.
    private(set) var safeAreaInsets = EdgeInsets()
    private var transform = CATransform3DIdentity
    private weak var view: PartsView?
    /// Whether somebody asked where it lies, not only for its size.
    var isWatched = false
    /// The shape around it that a program named, to run along its corners.
    var container: ContainerDrawing?
    /// The margins of the scrolled view or the screen around it.
    var margins: (() -> EdgeInsets)?
    /// The part of its room that is on the screen, if it is a scrolled one.
    var visiblePart: (() -> CGRect)?

    init(_ spaces: [AnyHashable: Spot] = [:]) { self.spaces = spaces }

    func note(_ rectangle: CGRect, _ look: Look, _ view: PartsView) {
        self.rectangle = look.real(rectangle)
        self.view = view
        transform = look.transform
        safeAreaInsets = look.room?.insets(of: rectangle) ?? EdgeInsets()
        isKnown = true
    }

    var visible: CGRect { return visiblePart?() ?? CGRect(origin: .zero, size: rectangle.size) }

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
        let room = look.room
        dress(group)
        let inside = CGRect(origin: .zero, size: whole.rectangle.size)
        group.arrange {
            var look = Look().turned(inputs.environment.layoutDirection, in: inside)
            look.room = room?.moved(-whole.rectangle.left, -whole.rectangle.top)
            place(Place(inside, whole.offer), look, group)
        }
    }
}
