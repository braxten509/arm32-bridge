// The tree of made views: what each kept from last time, and which to make again after a change.
//
// Used by `views.swift`, `modifiers.swift`, `platform_views.swift` and `scenes.swift`.
// Uses `sameness.swift` to see what changed, and `layout.swift` to show the result.
//
// Main parts, in order: `Node`, `make`, and `Updates`, which
// collects changes and carries them out in the main thread's next turn.

import Dispatch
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
    /// Counts up, so that changes are carried out in the order things were made.
    let number: Int
    private(set) var children: [AnyHashable: Node] = [:]
    private var used: Set<AnyHashable> = []
    /// The type of the view this was made for; another type at the same place gets a new node.
    private let kind: Any.Type
    var value: Any?
    var environment = EnvironmentValues()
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
    var endings: [() -> Void] = []

    init(updates: Updates, depth: Int, kind: Any.Type) {
        self.updates = updates
        self.depth = depth
        self.kind = kind
        Node.lastNumber += 1
        number = Node.lastNumber
    }

    func child(_ key: AnyHashable, _ kind: Any.Type) -> Node {
        used.insert(key)
        if let known = children[key] {
            if known.kind == kind { return known }
            updates.retire(known)
        }
        let made = Node(updates: updates, depth: depth + 1, kind: kind)
        children[key] = made
        return made
    }

    /// Runs `work`, which makes this node's children, and lets go of those it no longer made.
    func remaking<Answer>(_ work: () -> Answer) -> Answer {
        used = []
        let answer = work()
        for (key, child) in children where !used.contains(key) {
            children[key] = nil
            updates.retire(child)
        }
        return answer
    }

    /// Keeps the child at `key` for now; it is made again later.
    func keep(_ key: AnyHashable) { used.insert(key) }

    /// Runs a program's own code for this node, so that what it reads can make it stale later.
    func reading<Answer>(_ work: () -> Answer) -> Answer {
        let before = Node.current
        Node.current = self
        defer { Node.current = before }
        return withObservationTracking(work) { [weak self] in self?.becomeStale() }
    }

    func becomeStale() {
        guard !isGone else { return }
        isStale = true
        updates.add(self)
    }

    /// Ends this and everything below, the lowest first.
    func end() {
        isGone = true
        children.values.forEach { $0.end() }
        endings.forEach { $0() }
        endings = []
    }
}

/// Makes `view` at place `key` below `inputs`, or keeps what is there if nothing changed.
func make<Content: View>(_ view: Content, _ key: AnyHashable, _ inputs: _ViewInputs) -> _ViewOutputs {
    let node = inputs.node.child(key, Content.self)
    visit(node, view, inputs.environment)
    return _ViewOutputs { node.outputs.items() }
}

private func visit<Content: View>(_ node: Node, _ view: Content, _ environment: EnvironmentValues) {
    if !node.isStale, let last = node.value as? Kept<Content>, isSame(last.value, view) {
        if environment.stamp == node.environment.stamp { return }
        if node.isPicky, node.settingsRead.allSatisfy({ $0(environment) }) {
            node.environment = environment
            node.children.values.sorted { $0.number < $1.number }.forEach { $0.again?(environment) }
            return
        }
    }
    node.isStale = false
    node.value = Kept(value: view)
    node.environment = environment
    node.settingsRead = []
    node.again = { [unowned node] environment in visit(node, view, environment) }
    node.outputs = node.remaking {
        Content._makeView(view: _GraphValue(view), inputs: _ViewInputs(node: node, environment: environment))
    }
}

/// A value kept without the wrapping that `Any` gives an optional one.
struct Kept<Value> {
    let value: Value
}

/// When a waiting action's turn comes.
enum Moment: Int {
    case changed
    case subscribed
    case appeared
}

/// The changes of one screen that wait for the main thread's next turn.
final class Updates {
    private var stale: [Node] = []
    private var retired: [Node] = []
    private var actions: [(moment: Moment, run: () -> Void)] = []
    private var isWaiting = false
    /// The view that shows it, if this is a screen and not a list of windows.
    weak var host: HostingView?
    /// Lays the screen out again.
    var arrange: () -> Void = {}

    func add(_ node: Node) {
        stale.append(node)
        wait()
    }

    func retire(_ node: Node) {
        node.isGone = true
        retired.append(node)
    }

    /// Runs `action` once everything made in this turn is on the screen.
    func afterwards(_ moment: Moment = .appeared, _ action: @escaping () -> Void) {
        actions.append((moment, action))
        wait()
    }

    private func wait() {
        guard !isWaiting else { return }
        isWaiting = true
        DispatchQueue.main.async { self.carryOut() }
    }

    private func carryOut() {
        isWaiting = false
        // The highest first: making it again may already make those below.
        let nodes = stale.sorted { ($0.depth, $0.number) < ($1.depth, $1.number) }
        stale = []
        for node in nodes where node.isStale && !node.isGone { node.again?(node.environment) }
        arrange()
        finish()
    }

    /// Runs the waiting actions and ends what is gone, once the screen is laid out.
    func finish() {
        let waiting = actions
        actions = []
        for moment in [Moment.changed, .subscribed, .appeared] {
            for action in waiting where action.moment == moment { action.run() }
        }
        let ended = retired
        retired = []
        ended.forEach { $0.end() }
    }
}
