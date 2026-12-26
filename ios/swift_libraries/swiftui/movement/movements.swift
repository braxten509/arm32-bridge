// Values on their way from an old one to a new one, a step for each picture.
//
// Used by `parts_view.swift` for places on the screen, and by `nodes.swift` for views and modifiers whose
// numbers can move. Uses `Animation` for each step and `Updates` for the clock.
//
// Main parts, in order: `Waiting`, work that waits for the end of movements, `Movement`, one moving
// value, and `moved`, which gives a view or modifier the value to show now.

import Foundation

/// Work to run when the movements that a change started are over.
final class Waiting {
    private let completion: Completion
    private var open = 1

    init(_ completion: Completion) { self.completion = completion }

    var isWaitingForRest: Bool { return completion.criteria == .removed }

    func enter() { open += 1 }

    func leave() {
        open -= 1
        if open == 0 { DispatchQueue.main.async(execute: completion.run) }
    }
}

final class Movement<Value: VectorArithmetic> {
    /// One animation on its way. Several add up when a value changes again before the first is over.
    private struct Run {
        var way: Value
        var animation: Animation
        let start: TimeInterval
        var context: AnimationContext<Value>
        var waiting: [Waiting]
        var isOver = false
    }

    private(set) var target: Value
    private var runs: [Run] = []

    init(_ target: Value) { self.target = target }

    var isMoving: Bool { return !runs.isEmpty }

    /// Heads for `target`: along `transaction`'s animation, or at once.
    func go(to target: Value, _ transaction: Transaction, _ environment: EnvironmentValues, at now: TimeInterval) {
        guard target != self.target else { return }
        var way = target - self.target
        self.target = target
        // Without an animation it jumps, but what was on its way goes on from there.
        guard let animation = transaction.animation else { return }
        let waiting = transaction.waiting
        waiting.forEach { $0.enter() }
        if var last = runs.last,
            animation.shouldMerge(
                previous: last.animation, value: last.way, time: now - last.start, context: &last.context)
        {
            last.way += way
            last.animation = animation
            last.waiting += waiting
            runs[runs.count - 1] = last
            return
        }
        // One that never ends would go on under the new one; that starts where it is instead.
        for index in runs.indices where runs[index].animation.isEndless {
            var run = runs[index]
            guard let done = run.animation.animate(value: run.way, time: max(now - run.start, 0), context: &run.context)
            else { continue }
            way += run.way - done
            run.waiting.forEach { $0.leave() }
            runs[index].isOver = true
        }
        runs.removeAll { $0.isOver }
        let context = AnimationContext<Value>(environment: environment)
        runs.append(Run(way: way, animation: animation, start: now, context: context, waiting: waiting))
    }

    /// Where the value is at `now`. Animations that are over are dropped.
    func value(at now: TimeInterval) -> Value {
        var value = target
        for index in runs.indices {
            var run = runs[index]
            guard let done = run.animation.animate(value: run.way, time: max(now - run.start, 0), context: &run.context)
            else {
                run.waiting.forEach { $0.leave() }
                run.waiting = []
                run.isOver = true
                runs[index] = run
                continue
            }
            value -= run.way - done
            if run.context.isLogicallyComplete {
                run.waiting.filter { !$0.isWaitingForRest }.forEach { $0.leave() }
                run.waiting.removeAll { !$0.isWaitingForRest }
            }
            runs[index] = run
        }
        runs.removeAll { $0.isOver }
        return value
    }

    func finish() {
        runs.forEach { $0.waiting.forEach { $0.leave() } }
        runs = []
    }
}

/// `value` with the numbers to show now: on their way, if they changed in an animated change.
func moved<Value: Animatable>(_ value: Value, _ inputs: _ViewInputs, _ key: String) -> Value {
    let node = inputs.node
    let updates = node.updates
    guard let movement = node.kept[key] as? Movement<Value.AnimatableData> else {
        node.kept[key] = Movement(value.animatableData)
        return value
    }
    movement.go(to: value.animatableData, inputs.transaction, inputs.environment, at: updates.now)
    guard movement.isMoving else { return value }
    var shown = value
    shown.animatableData = movement.value(at: updates.now)
    if movement.isMoving { updates.keepMoving(node) }
    return shown
}

/// The same for a value of a type only known now; most can't move and are given back as they are.
func movedIfAnimatable<Value>(_ value: Value, _ inputs: _ViewInputs, _ key: String) -> Value {
    guard let animatable = value as? any Animatable else { return value }
    return moved(animatable, inputs, key) as? Value ?? value
}
