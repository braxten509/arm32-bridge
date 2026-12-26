// How views come and go: what they look like before they are there, and after they are gone.
//
// Used by the views whose content changes: choices, optional ones and lists. Uses `Node.leave` to keep a
// view until its way out is over, and the movements of the effects a transition is made of.
//
// Main parts, in order: `Transition` and the view it changes, `AnyTransition` and its kinds, the
// ready-made transitions, and `coming`, which shows content that may come and go.

import CoreGraphics

@frozen
public enum TransitionPhase: Hashable {
    case willAppear
    case identity
    case didDisappear

    public var isIdentity: Bool { return self == .identity }
    public var value: Double {
        switch self {
        case .willAppear: return -1
        case .identity: return 0
        case .didDisappear: return 1
        }
    }
}

public struct TransitionProperties: Sendable {
    public var hasMotion: Bool
    public init(hasMotion: Bool = true) { self.hasMotion = hasMotion }
}

public struct _Transition_ContentTransition {}

@preconcurrency
@MainActor
public protocol Transition {
    associatedtype Body: View
    @ViewBuilder
    func body(content: Content, phase: TransitionPhase) -> Body
    static var properties: TransitionProperties { get }
    typealias Content = PlaceholderContentView<Self>
    nonisolated func _makeContentTransition(transition: inout _Transition_ContentTransition)
}

extension Transition {
    public static var properties: TransitionProperties { return TransitionProperties() }
    nonisolated public func _makeContentTransition(transition: inout _Transition_ContentTransition) {}
    nonisolated public func apply<Changed: View>(content: Changed, phase: TransitionPhase) -> some View {
        return AppliedTransition(transition: self, phase: phase, content: content)
    }
    public func combined<Other: Transition>(with other: Other) -> some Transition {
        return CombinedTransition(first: self, second: other)
    }
    public func animation(_ animation: Animation?) -> some Transition {
        return AnimatedTransition(transition: self, animation: animation)
    }
}

/// Stands for a view that is made elsewhere, inside of what is done to it.
nonisolated public struct PlaceholderContentView<Value>: View {
    let content: ChangedContent
    public typealias Body = Never
    public static func _makeView(
        view: _GraphValue<PlaceholderContentView<Value>>, inputs: _ViewInputs
    ) -> _ViewOutputs { return view.value.content.make(inputs) }
}

/// A transition put on a view at one of its phases.
private struct AppliedTransition<Kind: Transition, Changed: View>: View {
    let transition: Kind
    let phase: TransitionPhase
    let content: Changed
    typealias Body = Never

    nonisolated static func _makeView(
        view: _GraphValue<AppliedTransition<Kind, Changed>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        let applied = view.value
        return changedByOwn(inputs, { _, inputs in make(applied.content, "changed", inputs) }) { content, inputs in
            make(TransitionBody(transition: applied.transition, phase: applied.phase, content: content), 0, inputs)
        }
    }
}

/// Runs a transition's own body.
private struct TransitionBody<Kind: Transition>: View {
    let transition: Kind
    let phase: TransitionPhase
    let content: ChangedContent
    typealias Body = Never

    nonisolated static func _makeView(
        view: _GraphValue<TransitionBody<Kind>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return onMain {
            let (transition, phase) = (view.value.transition, view.value.phase)
            let content = PlaceholderContentView<Kind>(content: view.value.content)
            return make(inputs.node.reading { transition.body(content: content, phase: phase) }, 0, inputs)
        }
    }
}

private struct CombinedTransition<First: Transition, Second: Transition>: Transition {
    let first: First
    let second: Second
    func body(content: Content, phase: TransitionPhase) -> some View {
        return second.apply(content: first.apply(content: content, phase: phase), phase: phase)
    }
}

/// A transition with a movement of its own, whatever the change around it has.
private struct AnimatedTransition<Kind: Transition>: Transition {
    let transition: Kind
    let animation: Animation?
    func body(content: Content, phase: TransitionPhase) -> some View {
        return transition.apply(content: content, phase: phase).transaction { [animation] in
            if !$0.disablesAnimations { $0.animation = animation }
        }
    }
}

// MARK: Any transition

@usableFromInline
internal class AnyTransitionBox {
    /// Whether it moves even in a change that has no animation.
    var isAnimated: Bool { return false }
    var isIdentity: Bool { return false }
    func made(_ phase: TransitionPhase, _ inputs: _ViewInputs, _ content: ChangedContent) -> _ViewOutputs {
        return .none
    }
    func combined(with other: AnyTransition) -> AnyTransition { return other }
    func animated(_ animation: Animation?) -> AnyTransition { return AnyTransition(self) }
    /// The two kinds are only known here and there: first this one, then that of `removal`.
    func asymmetric(removal: AnyTransition) -> AnyTransition { return removal }
    func asymmetric<Insertion: Transition>(insertion: Insertion) -> AnyTransition { return AnyTransition(self) }
    func combined<First: Transition>(after first: First) -> AnyTransition { return AnyTransition(self) }
}

private final class TransitionBox<Kind: Transition>: AnyTransitionBox {
    private let transition: Kind
    private let hasAnimation: Bool

    init(_ transition: Kind, isAnimated: Bool = false) {
        self.transition = transition
        hasAnimation = isAnimated
    }

    override var isAnimated: Bool { return hasAnimation }
    override var isIdentity: Bool { return transition is IdentityTransition }

    override func made(_ phase: TransitionPhase, _ inputs: _ViewInputs, _ content: ChangedContent) -> _ViewOutputs {
        return make(TransitionBody(transition: transition, phase: phase, content: content), 0, inputs)
    }
    override func combined(with other: AnyTransition) -> AnyTransition { return other.box.combined(after: transition) }
    override func combined<First: Transition>(after first: First) -> AnyTransition {
        return AnyTransition(
            TransitionBox<CombinedTransition<First, Kind>>(
                CombinedTransition(first: first, second: transition), isAnimated: hasAnimation))
    }
    override func animated(_ animation: Animation?) -> AnyTransition {
        let animated = AnimatedTransition(transition: transition, animation: animation)
        return AnyTransition(TransitionBox<AnimatedTransition<Kind>>(animated, isAnimated: animation != nil))
    }
    override func asymmetric(removal: AnyTransition) -> AnyTransition {
        return removal.box.asymmetric(insertion: transition)
    }
    override func asymmetric<Insertion: Transition>(insertion: Insertion) -> AnyTransition {
        return AnyTransition(
            TransitionBox<AsymmetricTransition<Insertion, Kind>>(
                AsymmetricTransition(insertion: insertion, removal: transition), isAnimated: hasAnimation))
    }
}

@frozen
public struct AnyTransition {
    fileprivate let box: AnyTransitionBox

    public init<Kind: Transition>(_ transition: Kind) { box = TransitionBox(transition) }
    fileprivate init(_ box: AnyTransitionBox) { self.box = box }

    /// Whether a view with it comes and goes on its way in `transaction`, not at once.
    func isMoving(_ transaction: Transaction) -> Bool {
        guard !box.isIdentity, !transaction.disablesAnimations else { return false }
        return box.isAnimated || transaction.animation != nil
    }

    func made(_ phase: TransitionPhase, _ inputs: _ViewInputs, _ content: ChangedContent) -> _ViewOutputs {
        return box.made(phase, inputs, content)
    }

    public static func asymmetric(insertion: AnyTransition, removal: AnyTransition) -> AnyTransition {
        let isAnimated = insertion.box.isAnimated || removal.box.isAnimated
        let both = insertion.box.asymmetric(removal: removal)
        return isAnimated && !both.box.isAnimated ? AnyTransition(AlwaysAnimated(both.box)) : both
    }
    public func combined(with other: AnyTransition) -> AnyTransition {
        let isAnimated = box.isAnimated || other.box.isAnimated
        let both = box.combined(with: other)
        return isAnimated && !both.box.isAnimated ? AnyTransition(AlwaysAnimated(both.box)) : both
    }
    public func animation(_ animation: Animation?) -> AnyTransition { return box.animated(animation) }

    public static func modifier<Changer: ViewModifier>(active: Changer, identity: Changer) -> AnyTransition {
        return AnyTransition(ModifierTransition(active: active, identity: identity))
    }
    nonisolated(unsafe) public static let opacity = AnyTransition(OpacityTransition())
    public static var identity: AnyTransition { return AnyTransition(IdentityTransition()) }
    public static var slide: AnyTransition { return AnyTransition(SlideTransition()) }
    public static var scale: AnyTransition { return AnyTransition(ScaleTransition(1e-5)) }
    public static func scale(scale: CGFloat, anchor: UnitPoint = .center) -> AnyTransition {
        return AnyTransition(ScaleTransition(Double(scale), anchor: anchor))
    }
    public static func move(edge: Edge) -> AnyTransition { return AnyTransition(MoveTransition(edge: edge)) }
    public static func push(from edge: Edge) -> AnyTransition { return AnyTransition(PushTransition(edge: edge)) }
    public static func offset(_ offset: CGSize) -> AnyTransition { return AnyTransition(OffsetTransition(offset)) }
    public static func offset(x: CGFloat = 0, y: CGFloat = 0) -> AnyTransition {
        return offset(CGSize(width: x, height: y))
    }
}

/// One of whose parts moves by itself.
private final class AlwaysAnimated: AnyTransitionBox {
    private let inner: AnyTransitionBox
    init(_ inner: AnyTransitionBox) { self.inner = inner }
    override var isAnimated: Bool { return true }
    override func made(_ phase: TransitionPhase, _ inputs: _ViewInputs, _ content: ChangedContent) -> _ViewOutputs {
        return inner.made(phase, inputs, content)
    }
    override func combined(with other: AnyTransition) -> AnyTransition { return inner.combined(with: other) }
    override func combined<First: Transition>(after first: First) -> AnyTransition {
        return inner.combined(after: first)
    }
    override func animated(_ animation: Animation?) -> AnyTransition { return inner.animated(animation) }
    override func asymmetric(removal: AnyTransition) -> AnyTransition { return inner.asymmetric(removal: removal) }
    override func asymmetric<Insertion: Transition>(insertion: Insertion) -> AnyTransition {
        return inner.asymmetric(insertion: insertion)
    }
}

/// Tells a container how a view comes and goes.
@usableFromInline
internal struct TransitionTraitKey: _ViewTraitKey {
    @inlinable
    internal static var defaultValue: AnyTransition { return .opacity }
}

extension View {
    @inlinable
    @_disfavoredOverload
    nonisolated public func transition(_ transition: AnyTransition) -> some View {
        return _trait(TransitionTraitKey.self, transition)
    }
    @export(implementation)
    nonisolated public func transition<Kind: Transition>(_ transition: Kind) -> some View {
        return self.transition(AnyTransition(transition))
    }
}

// MARK: Coming and going

/// Content that is there now and may not have been before, or not be later.
private struct Coming<Content: View>: View {
    let content: Content
    /// What a list of data calls it.
    let identity: AnyHashable?
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Coming<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        let node = inputs.node
        let content = make(view.value.content, "content", inputs)
        let way = node.kept["way"] as? WayInAndOut ?? WayInAndOut()
        let isFirst = node.kept["way"] == nil
        node.kept["way"] = way
        way.inputs = inputs
        way.content = content
        if isFirst, node.parent?.isNew == false { way.begin() } else { way.goOn() }
        node.leave = { [unowned way] done in way.leave(done) }
        node.comeBack = { [unowned way] in way.comeBack() }
        return _ViewOutputs(
            items: { [unowned way] in way.items(view.value.identity) }, preferences: content.preferences)
    }
}

/// The transitions of some content, one for each of its parts.
private final class WayInAndOut {
    var inputs: _ViewInputs?
    var content = _ViewOutputs.none
    private var parts: [Int: (transition: AnyTransition, content: ChangedContent, shown: _ViewOutputs)] = [:]
    private var lastPlaces: [Int: Place] = [:]
    private var isLeaving = false
    /// Counts the ways out, as a new one may begin before the last is over.
    private var tries = 0

    private func show(_ index: Int, _ transition: AnyTransition, _ phase: TransitionPhase, _ inputs: _ViewInputs) {
        let part = parts[index]?.content ?? ChangedContent()
        part.made = { [unowned self] _, _ in
            _ViewOutputs { [unowned self] in
                let items = content.items()
                return items.indices.contains(index) ? [items[index]] : []
            }
        }
        let node = inputs.node.child("transition \(index)", ChangedContent.self)
        parts[index] = (transition, part, transition.made(phase, inputs.at(node), part))
    }

    /// Shows new content on its way in, if the change has it come in one.
    func begin() {
        guard let inputs else { return }
        let transaction = inputs.transaction
        for (index, item) in content.items().enumerated() {
            let transition = item.trait(TransitionTraitKey.self)
            guard transition.isMoving(transaction) else { continue }
            show(index, transition, .willAppear, inputs)
            show(index, transition, .identity, inputs)
        }
    }

    /// Keeps the transitions that there are, now that the content is made again.
    func goOn() {
        guard let inputs else { return }
        for (index, part) in parts { show(index, part.transition, isLeaving ? .didDisappear : .identity, inputs) }
    }

    func leave(_ done: @escaping () -> Void) -> Bool {
        guard var inputs else { return false }
        let transaction = inputs.transaction
        let ways = content.items().map { $0.trait(TransitionTraitKey.self) }
        guard ways.contains(where: { $0.isMoving(transaction) }) else { return false }
        isLeaving = true
        tries += 1
        let ownTry = tries
        let end = Waiting(
            Completion(criteria: .removed) { [weak self] in
                guard let self, isLeaving, tries == ownTry else { return }
                done()
            })
        let round = inputs.node.updates.round
        inputs.around.changes.append { [updates = inputs.node.updates] transaction in
            if updates.round == round { transaction.waiting.append(end) }
        }
        for (index, transition) in ways.enumerated() where transition.isMoving(transaction) {
            if parts[index] == nil { show(index, transition, .identity, inputs) }
            show(index, transition, .didDisappear, inputs)
        }
        end.leave()
        return true
    }

    func comeBack() {
        isLeaving = false
        goOn()
    }

    func items(_ identity: AnyHashable?) -> [Item] {
        let isLeaving = isLeaving
        return content.items().enumerated().map { index, item in
            var shown = parts[index]?.shown.items().first ?? item
            shown.traits = item.traits
            shown.isLeaving = isLeaving || item.isLeaving
            shown.identity = item.identity ?? identity
            return shown.placed { [unowned self] whole, look, host, place in
                if !isLeaving { lastPlaces[index] = whole }
                place(isLeaving ? lastPlaces[index] ?? whole : whole, look, host)
            }
        }
    }
}

/// Makes content that may come and go, at place `key`.
func coming<Content: View>(
    _ content: Content, _ key: AnyHashable, _ inputs: _ViewInputs, _ identity: AnyHashable? = nil
) -> _ViewOutputs { return make(Coming(content: content, identity: identity), key, inputs) }

/// All of `outputs`, which `coming` made, over those now on their way out.
func comings(_ outputs: [_ViewOutputs], _ inputs: _ViewInputs) -> _ViewOutputs {
    let all = _ViewOutputs.joined(outputs)
    return _ViewOutputs(
        items: { [unowned node = inputs.node] in node.leaving.flatMap { $0.outputs.items() } + all.items() },
        preferences: all.preferences)
}
