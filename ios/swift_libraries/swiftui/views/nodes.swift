// The tree of made views: what each kept from last time, and which to make again after a change.
//
// Used by `views.swift`, `modifiers.swift`, `platform_views.swift` and `scenes.swift`.
// Uses `sameness.swift` to see what changed, and `updates.swift` to have it made again later.
//
// Main parts, in order: `Node`, `make`, and `Kept`.

import Observation

/// Runs main thread code from the calls that SwiftUI's protocols don't bind to that thread.
func onMain<Answer>(_ work: @MainActor () -> Answer) -> Answer {
    return withoutActuallyEscaping(work) { work in unsafeBitCast(work, to: (() -> Answer).self)() }
}

/// One made view, modifier or scene.
final class Node {
    /// The node whose body or update runs now; what that reads is noted down for it.
    static var current: Node?
    private static var lastNumber = 0

    let updates: Updates
    let depth: Int
    private(set) weak var parent: Node?
    /// The change that this was made in.
    private let firstRound: Int
    /// Counts up, so that changes are carried out in the order things were made.
    let number: Int
    private var children: [AnyHashable: Node] = [:]
    private var used: Set<AnyHashable> = []
    /// Children that are gone but still on their way out.
    private var leavingByKey: [(key: AnyHashable, node: Node)] = []
    /// The type of the view this was made for; another type at the same place gets a new node.
    private let kind: Any.Type
    var value: Any?
    /// Settings and surroundings that count instead of those of its holder, for a view shown elsewhere.
    var placement: (environment: EnvironmentValues, around: Surroundings)?
    var environment = EnvironmentValues()
    /// Which way the stack around it runs.
    var axis: Axis?
    var outputs = _ViewOutputs.none
    var isStale = false
    var isGone = false
    /// Whether only what it read counts when settings around it change, not every setting.
    var isPicky = false
    /// Each says whether a setting that was read is still the same.
    var settingsRead: [(EnvironmentValues) -> Bool] = []
    /// Makes this again: with new settings, or because it is stale.
    var again: ((EnvironmentValues) -> Void)?
    /// What a view's properties, or a primitive view, keep from one time to the next.
    var kept: [AnyHashable: Any] = [:]
    /// Begins its way out, if it has one, and later calls what it is given.
    var leave: ((@escaping () -> Void) -> Bool)?
    /// Turns back from its way out, as it is wanted again after all.
    var comeBack: (() -> Void)?
    private var endings: [() -> Void] = []
    /// Whether it is kept, but off the screen, as a row of a long list that was scrolled away.
    var isAway: Bool { return isOut || isHolderAway }
    private var isOut = false
    private var isHolderAway = false
    /// Has the next node start off the screen, for a list that only then finds out whether it is seen.
    static var isNextOut = false
    /// Told when it goes off the screen without ending, and when it is back.
    var wentAway: (() -> Void)?
    var cameBack: (() -> Void)?

    init(updates: Updates, parent: Node?, kind: Any.Type) {
        self.updates = updates
        self.parent = parent
        self.kind = kind
        depth = (parent?.depth ?? -1) + 1
        firstRound = updates.round
        Node.lastNumber += 1
        number = Node.lastNumber
        isHolderAway = parent?.isAway ?? false
        isOut = Node.isNextOut
        Node.isNextOut = false
    }

    /// Has this and all below go off the screen, or come back unless what holds it is off the screen.
    func setAway(_ isAway: Bool) { changeAway { isOut = isAway } }

    private func changeAway(_ change: () -> Void) {
        let before = isAway
        change()
        guard isAway != before else { return }
        if before { cameBack?() }
        childrenInOrder.forEach { child in child.changeAway { child.isHolderAway = isAway } }
        if !before { wentAway?() }
    }

    var isInNavigationList: Bool {
        if String(reflecting: kind).hasPrefix("SwiftUI.List<") { return true }
        return parent?.isInNavigationList ?? false
    }

    /// Those that are there, in the order they were made.
    var childrenInOrder: [Node] { return children.values.sorted { $0.number < $1.number } }

    /// Why it is made now, as programs print it to find out: itself new, or something that it keeps changed.
    var reason: String { return isNew ? "@self, @identity" : isStale ? "@dependencies" : "@self" }

    /// Whether this came with the change that is carried out now.
    var isNew: Bool { return firstRound == updates.round }
    var leaving: [Node] { return leavingByKey.map { $0.node } }

    func child(_ key: AnyHashable, _ kind: Any.Type) -> Node {
        used.insert(key)
        if let known = children[key] {
            if known.kind == kind { return known }
            letGo(known, key)
        }
        if let place = leavingByKey.lastIndex(where: { $0.key == key && $0.node.kind == kind }) {
            let known = leavingByKey.remove(at: place).node
            known.comeBack?()
            children[key] = known
            return known
        }
        let made = Node(updates: updates, parent: self, kind: kind)
        children[key] = made
        return made
    }

    func child(at key: AnyHashable) -> Node? { return children[key] }

    /// Keeps the child at `key` for now; it is made again later.
    func keep(_ key: AnyHashable) { used.insert(key) }

    /// What the child at `key` shows, if there is one.
    func outputsOfChild(_ key: AnyHashable) -> _ViewOutputs { return children[key]?.outputs ?? .none }

    /// Runs `work`, which makes this node's children, and lets go of those it no longer made.
    func remaking<Answer>(_ work: () -> Answer) -> Answer {
        used = []
        let answer = work()
        let dropped = children.filter { !used.contains($0.key) }.sorted { $0.value.number < $1.value.number }
        for (key, child) in dropped {
            children[key] = nil
            letGo(child, key)
        }
        return answer
    }

    private func letGo(_ child: Node, _ key: AnyHashable) {
        let isLeaving = child.leave?({ [weak self, weak child] in
            guard let self, let child, let place = leavingByKey.firstIndex(where: { $0.node === child }) else { return }
            leavingByKey.remove(at: place)
            updates.retire(child)
            updates.arrangeSoon()
        })
        if isLeaving == true { leavingByKey.append((key, child)) } else { updates.retire(child) }
    }

    /// Runs a program's own code for this node, so that what it reads can make it stale later.
    func reading<Answer>(_ work: () -> Answer) -> Answer {
        let before = Node.current
        Node.current = self
        defer { Node.current = before }
        return withObservationTracking(work) { [weak self] in
            self?.becomeStale()
            self?.updates.settleBeforeOthers()
        }
    }

    func becomeStale() {
        guard !isGone else { return }
        updates.add(self)
    }

    /// Runs `work` when this ends, last added first, as later parts may need earlier ones.
    func atEnd(_ work: @escaping () -> Void) { endings.append(work) }

    /// Ends this and everything below, the lowest first.
    func end() {
        isGone = true
        (childrenInOrder + leaving).reversed().forEach { $0.end() }
        children = [:]
        leavingByKey = []
        endings.reversed().forEach { $0() }
        endings = []
        (again, leave, comeBack, wentAway, cameBack) = (nil, nil, nil, nil, nil)
        outputs = .none
        kept = [:]
    }
}

/// Makes `view` at place `key` below `inputs`, or keeps what is there if nothing changed.
@discardableResult
func make<Content: View>(_ view: Content, _ key: AnyHashable, _ inputs: _ViewInputs) -> _ViewOutputs {
    let node = inputs.node.child(key, Content.self)
    visit(node, view, inputs.environment, inputs.around)
    return _ViewOutputs(entries: { node.outputs.entries() }, preferences: { node.outputs.preferences($0) })
}

private func visit<Content: View>(
    _ node: Node, _ view: Content, _ environment: EnvironmentValues, _ around: Surroundings
) {
    let around = node.placement?.around ?? around
    let environment = node.placement?.environment ?? environment
    if !node.isStale, let last = node.value as? Kept<Content>, isSame(last.value, view), node.axis == around.axis {
        if environment.stamp == node.environment.stamp { return }
        if node.isPicky, node.settingsRead.allSatisfy({ $0(environment) }) {
            node.environment = environment
            node.childrenInOrder.forEach { $0.again?(environment) }
            return
        }
    }
    node.isStale = false
    node.value = Kept(value: view)
    node.environment = environment
    node.axis = around.axis
    node.settingsRead = []
    node.again = { [unowned node] environment in visit(node, view, environment, around) }
    let inputs = _ViewInputs(node: node, environment: environment, around: around)
    let shown = movedIfAnimatable(view, inputs, "moving view")
    node.outputs = node.remaking { Content._makeView(view: _GraphValue(shown), inputs: inputs) }
}

/// A value kept without the wrapping that `Any` gives an optional one.
struct Kept<Value>: AnyKept {
    var value: Value
    var anyValue: Any { return value }
}

protocol AnyKept {
    var anyValue: Any { get }
}
