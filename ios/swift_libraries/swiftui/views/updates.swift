// Collects a screen's changes and carries them out in the main thread's next turn.
//
// Used by every node of a screen. Uses UIKit's display link as the clock of what moves.
//
// Main parts, in order: `Moment`, and `Updates` with its queue, its clock and its endings.

import Dispatch
import Foundation
import QuartzCore

/// When a waiting action's turn comes. Those of one moment run last to first where an iPhone does so.
enum Moment: Int, CaseIterable {
    /// A view that is kept went off the screen.
    case disappeared
    case changed
    case subscribed
    /// A view that is alone in its place, as over or behind another one.
    case aloneAppeared
    case listedAppeared
    case later

    var isBackwards: Bool { return self != .subscribed && self != .later }
}

final class Updates {
    let listEditMode = KeptValue(EditMode.inactive)
    /// The change now carried out: what `State` was told along with its new value.
    private(set) var transaction = Transaction()
    /// Counts the changes carried out, to tell whether something happened in this one.
    private(set) var round = 0
    /// The time of the picture being made; the same for everything that moves.
    private(set) var now = CACurrentMediaTime()
    /// The view that shows it, if this is a screen and not a list of windows.
    weak var host: HostingView?
    /// Lays the screen out again.
    var arrange: () -> Void = {}

    private var stale: [Node] = []
    private var pending = Transaction()
    private var held: [Waiting] = []
    private var retired: [Node] = []
    private var actions: [(moment: Moment, run: () -> Void)] = []
    private var isWaiting = false
    private var isCarryingOut = false
    private var moving: [Node] = []
    private var isMoving = false
    private var clock: Clock?
    var touchFrame: (() -> Void)?

    /// Has `node` made again. Whatever it read is only about to change, not changed yet.
    func add(_ node: Node) {
        take(.now)
        node.isStale = true
        stale.append(node)
        wait()
    }

    /// Notes what goes along with the changes that come now, until they are carried out.
    private func take(_ transaction: Transaction) {
        // Changes that move in different ways are carried out one after another.
        if isWaiting, !isCarryingOut, !transaction.isSame(as: pending), Thread.isMainThread { carryOutChanges() }
        if stale.isEmpty { pending = transaction } else { pending.merge(transaction) }
        for waiting in transaction.waiting where !held.contains(where: { $0 === waiting }) {
            waiting.enter()
            held.append(waiting)
        }
    }

    /// Those with a changed model that tells of its first change only, so that a later one that moves in
    /// another way would go unseen.
    private static var unsettled: [Updates] = []

    func settleBeforeOthers() {
        if !isCarryingOut, !Updates.unsettled.contains(where: { $0 === self }) { Updates.unsettled.append(self) }
    }

    /// Carries out what such models changed, before changes begin that move in another way.
    static func settle() {
        guard !unsettled.isEmpty, Thread.isMainThread else { return }
        let waiting = unsettled
        unsettled = []
        waiting.forEach { $0.carryOutChanges() }
    }

    func retire(_ node: Node) {
        node.isGone = true
        retired.append(node)
    }

    /// Runs `action` once everything made in this turn is on the screen.
    func afterwards(_ moment: Moment = .later, _ action: @escaping () -> Void) {
        actions.append((moment, action))
        wait()
    }

    /// Has the screen laid out in the next turn.
    func arrangeSoon() {
        take(.now)
        wait()
    }

    /// Sees in the next turn whether the screen went away or came back.
    func lookSoon() { wait() }

    /// Whether changes wait until the screen, which was taken away, is shown again.
    private(set) var isAsleep = false

    private func wait() {
        guard !isWaiting else { return }
        isWaiting = true
        DispatchQueue.main.async { self.carryOut() }
    }

    /// Carries out what waits right now, as when a program asks for the size of a changed screen.
    func carryOut() {
        isWaiting = false
        Updates.unsettled.removeAll { $0 === self }
        let isAway = host?.isAway ?? false
        if isAsleep, !isAway {
            isAsleep = false
            host?.top?.setAway(false)
            finish()
        }
        carryOutChanges()
        finish()
        if isAway, !isAsleep {
            host?.top?.setAway(true)
            finish()
            isAsleep = true
        }
        tick()
    }

    /// Makes the changed views and the layout anew, but doesn't tell the program yet.
    private func carryOutChanges() {
        guard !isCarryingOut, !isAsleep else { return }
        isCarryingOut = true
        if clock == nil { now = CACurrentMediaTime() }
        round += 1
        transaction = pending
        pending = Transaction()
        let told = held
        held = []
        // The highest first: making it again may already make those below.
        let nodes = stale.sorted { ($0.depth, $0.number) < ($1.depth, $1.number) }
        stale = []
        for node in nodes where node.isStale && !node.isGone { node.again?(node.environment) }
        arrange()
        transaction = Transaction()
        isCarryingOut = false
        told.forEach { $0.leave() }
    }

    /// Runs the waiting actions and ends what is gone, once the screen is laid out.
    func finish() {
        let waiting = actions
        actions = []
        for moment in Moment.allCases {
            let ready = waiting.filter { $0.moment == moment }
            for action in moment.isBackwards ? ready.reversed() : ready { action.run() }
        }
        let ended = retired
        retired = []
        ended.forEach { $0.end() }
    }

    // MARK: Watching a layout

    /// What to look at after each layout, by the node that asks.
    private var watching: [Int: (node: Node, look: () -> Void)] = [:]
    private var isArrangedAgain = false
    var isWatching: Bool { return !watching.isEmpty }

    /// Calls `look` once each layout is done, until `node` ends or asks for something else.
    func watch(_ node: Node, _ look: @escaping () -> Void) {
        if watching[node.number] == nil {
            node.atEnd { [weak self, number = node.number] in self?.watching[number] = nil }
        }
        watching[node.number] = (node, look)
    }

    /// Has the layout just done repeated, as a part of it was made from values that changed meanwhile.
    func arrangeAgain() { isArrangedAgain = true }

    /// Runs `arrange`, and again for what needs it, but not forever.
    func arranging(_ arrange: () -> Void) {
        for _ in 0..<4 {
            isArrangedAgain = false
            arrange()
            for (_, watch) in watching.sorted(by: { $0.key < $1.key }) where !watch.node.isGone { watch.look() }
            if !isArrangedAgain { return }
        }
    }

    /// Lays out with `arrange` outside of a round of changes, as when a finger scrolls.
    func arrangeNow(_ arrange: () -> Void) {
        if clock == nil, !isCarryingOut { now = CACurrentMediaTime() }
        arrange()
        finish()
        tick()
    }

    // MARK: The clock

    /// Makes `node` again for the next picture, as something in it moves.
    func keepMoving(_ node: Node) { moving.append(node) }

    /// Lays the screen out again for the next picture, as a part of it moves.
    func keepMoving() { isMoving = true }

    private func tick() {
        let goesOn = !isAsleep && (isMoving || !moving.isEmpty)
        if goesOn, clock == nil {
            clock = Clock { [weak self] time in self?.step(time) }
        } else if !goesOn {
            clock?.stop()
            clock = nil
        }
    }

    private func step(_ time: CFTimeInterval) {
        now = time
        let nodes = moving
        moving = []
        isMoving = false
        touchFrame?()
        for node in nodes where !node.isGone {
            node.isStale = true
            stale.append(node)
        }
        carryOut()
    }
}

/// A display link that doesn't keep whoever listens to it.
private final class Clock: NSObject {
    private var link: CADisplayLink?
    private let tick: (CFTimeInterval) -> Void

    init(_ tick: @escaping (CFTimeInterval) -> Void) {
        self.tick = tick
        super.init()
        let link = CADisplayLink(target: self, selector: #selector(step))
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    @objc
    private func step(_ link: CADisplayLink) { tick(link.targetTimestamp) }

    func stop() { link?.invalidate() }
}
