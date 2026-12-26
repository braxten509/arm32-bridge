// Reveals a row's actions when a finger swipes across it.
//
// Used by list rows and standalone swipe containers.
// Uses UIKit's pan recognizer and the usual SwiftUI touch delivery for actions.
//
// Main parts, in order: action traits, the swipe coordinator, and row presentation.

import UIKit

struct ListSwipeActions {
    let edge: HorizontalEdge
    let fullSwipe: Bool
    let content: AnyView
    let changed: (Bool) -> Void
}

struct ListSwipeActionsKey: _ViewTraitKey {
    static let defaultValue: [ListSwipeActions] = []
}

private nonisolated struct ListSwipeActionModifier: ViewModifier {
    let actions: ListSwipeActions
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return body(_Graph(), inputs).changing { item in
            var changed = item
            let actions = item.trait(ListSwipeActionsKey.self) + [modifier.value.actions]
            changed.traits[ObjectIdentifier(ListSwipeActionsKey.self)] = Kept(value: actions)
            return changed
        }
    }
}

extension View {
    nonisolated public func swipeActions<Actions: View>(
        edge: HorizontalEdge = .trailing, allowsFullSwipe: Bool = true, @ViewBuilder content: () -> Actions
    ) -> some View {
        return swipeActions(edge: edge, allowsFullSwipe: allowsFullSwipe, content: content,
                            onPresentationChanged: { _ in })
    }

    nonisolated public func swipeActions(
        edge: HorizontalEdge = .trailing, allowsFullSwipe: Bool = true,
        @ViewBuilder content: () -> some View, onPresentationChanged: @escaping (Bool) -> Void
    ) -> some View {
        let actions = ListSwipeActions(edge: edge, fullSwipe: allowsFullSwipe, content: AnyView(content()),
                                       changed: onPresentationChanged)
        return modifier(ListSwipeActionModifier(actions: actions))
    }

    nonisolated public func swipeActionsContainer() -> some View {
        return modifier(SwipeRowsContainer())
    }
}

private nonisolated struct SwipeRowsContainer: ViewModifier {
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return body(_Graph(), inputs).changingEach { key, item in
            onMain { listSwiping(item, key, inputs) }
        }
    }
}

@MainActor
private final class SwipeRows {
    weak var current: SwipeRow?
}

@MainActor
private final class SwipeRow: NSObject, UIGestureRecognizerDelegate {
    let surface = PartsView()
    let foreground = PartsView()
    let actions = PartsView()
    let background = UIView(frame: .zero)
    weak var coordinator: SwipeRows?
    var options: [ListSwipeActions] = []
    var direction = LayoutDirection.leftToRight
    var draw: () -> Void = {}
    var time: () -> TimeInterval = { 0 }
    var offset: CGFloat = 0
    private var start: CGFloat = 0
    private var openEdge: HorizontalEdge?
    var targetWidth: CGFloat = 0
    var firstAction: CGRect?

    init(coordinator: SwipeRows) {
        self.coordinator = coordinator
        super.init()
        let pan = UIPanGestureRecognizer(target: self, action: #selector(drag(_:)))
        pan.delegate = self
        surface.addGestureRecognizer(pan)
        surface.clipsToBounds = true
        background.isUserInteractionEnabled = false
    }

    func side(_ distance: CGFloat) -> HorizontalEdge {
        let towardTrailing = direction == .leftToRight ? distance > 0 : distance < 0
        return towardTrailing ? .leading : .trailing
    }

    func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
        guard let pan = recognizer as? UIPanGestureRecognizer else { return false }
        let velocity = pan.velocity(in: surface)
        return abs(velocity.x) > abs(velocity.y)
            && (openEdge != nil || options.contains { $0.edge == side(velocity.x) })
    }

    @objc private func drag(_ pan: UIPanGestureRecognizer) {
        switch pan.state {
        case .began:
            if coordinator?.current !== self { coordinator?.current?.close() }
            coordinator?.current = self
            start = offset
            foreground.touchDelivery.cancel()
        case .changed:
            let proposed = start + pan.translation(in: surface).x
            offset = options.contains { $0.edge == side(proposed) } ? proposed : 0
            offset = max(-surface.bounds.size.width, min(surface.bounds.size.width, offset))
            draw()
        case .ended:
            let edge = side(offset)
            guard let action = options.last(where: { $0.edge == edge }), abs(offset) > 24 else { close(); return }
            let distance = abs(offset)
            let full = action.fullSwipe && distance >= max(surface.bounds.size.width * 0.6, 72)
            offset = (offset < 0 ? -1 : 1) * min(targetWidth, surface.bounds.size.width)
            present(edge)
            draw()
            if full { activateFirst(); close() }
        case .cancelled, .failed: close()
        default: break
        }
    }

    func close() {
        offset = 0
        present(nil)
        draw()
    }

    private func present(_ edge: HorizontalEdge?) {
        guard edge != openEdge else { return }
        let previous = openEdge
        openEdge = edge
        options.last { $0.edge == previous }?.changed(false)
        options.last { $0.edge == edge }?.changed(true)
    }

    private func activateFirst() {
        guard let point = firstAction?.middle else { return }
        var hit = actions.hitTest(point, with: nil)
        while let view = hit, view !== actions {
            if let button = view as? UIControl {
                button.sendActions(for: .touchUpInside)
                return
            }
            hit = view.superview
        }
        guard let area = actions.touchAreas.reversed().first(where: { $0.contains(point) }) else { return }
        let touch = area.begin()
        var sample = TouchSample(phase: .began, position: point, time: time(), tapCount: 1,
                                 kind: .directTouch, modifiers: [], separation: nil)
        touch.receive(sample)
        sample.phase = .ended
        touch.receive(sample)
    }
}

private struct SwipeRowKey: Hashable { let row: PartKey }

@MainActor
func listSwiping(_ row: Item, _ key: PartKey, _ inputs: _ViewInputs) -> Item {
    var options = row.trait(ListSwipeActionsKey.self)
    let edits = row.trait(RowEditsKey.self)
    if !options.contains(where: { $0.edge == .trailing }),
        let delete = edits.delete, !row.trait(IsDeleteDisabledTraitKey.self) {
        options.append(ListSwipeActions(
            edge: .trailing, fullSwipe: true, content: AnyView(Button(role: .destructive, action: delete) {
                Label("Delete", systemImage: "trash")
            }), changed: { _ in }))
    }
    guard !options.isEmpty, inputs.environment.isEnabled else { return row }
    let node = inputs.node
    let group = node.kept["swipe rows"] as? SwipeRows ?? SwipeRows()
    node.kept["swipe rows"] = group
    let identifier = SwipeRowKey(row: key)
    let state = node.kept[identifier] as? SwipeRow ?? SwipeRow(coordinator: group)
    node.kept[identifier] = state
    state.options = options
    state.direction = inputs.environment.layoutDirection
    state.time = { [weak node] in node?.updates.now ?? 0 }

    return row.placed { whole, look, host, _ in
        host.show(state.surface, whole.rectangle, look, inputs)
        let size = whole.rectangle.size
        state.draw = { [weak state] in
            guard let state else { return }
            let zero = CGRect(origin: .zero, size: size)
            let local = Look().turned(inputs.environment.layoutDirection, in: zero)
            state.surface.arrange {
                if state.offset != 0, let swipe = state.options.last(where: { $0.edge == state.side(state.offset) }) {
                    drawActions(swipe, state, zero, key, inputs)
                }
                state.surface.show(state.foreground, zero.moved(state.offset, 0), Look(), inputs)
                state.foreground.arrange { row.place(Place(zero, whole.offer), local, state.foreground) }
            }
        }
        state.draw()
    }
}

@MainActor
private func drawActions(_ swipe: ListSwipeActions, _ state: SwipeRow, _ frame: CGRect, _ key: PartKey,
                         _ inputs: _ViewInputs) {
    let name = swipe.edge == .leading ? "leading swipe" : "trailing swipe"
    let items = listAccessories(swipe.content, name, key, inputs)
    guard !items.isEmpty else { return }
    let extent = min(frame.size.width, CGFloat(items.count) * 76)
    state.targetWidth = extent
    let width = max(extent, abs(state.offset)) / CGFloat(items.count)
    let start = state.offset > 0 ? 0 : frame.size.width - width * CGFloat(items.count)
    let actionsFrame = CGRect(start, 0, width * CGFloat(items.count), frame.size.height)
    state.surface.show(state.actions, actionsFrame, Look(), inputs)
    state.actions.arrange {
        state.background.backgroundColor = .systemGray
        state.actions.show(state.background, CGRect(origin: .zero, size: actionsFrame.size), Look(), inputs)
        for (number, item) in items.enumerated() {
            let column = state.offset > 0 ? number : items.count - 1 - number
            let cell = CGRect(CGFloat(column) * width, 0, width, frame.size.height)
            if number == 0 { state.firstAction = cell }
            let place = aligned(item, ProposedViewSize(cell.size), in: cell, .center)
            item.place(place, Look(), state.actions)
        }
    }
}
