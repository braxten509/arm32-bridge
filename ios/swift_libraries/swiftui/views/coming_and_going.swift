// Shows content that may come and go, with the transitions it asks for.
//
// Used by the views whose content changes: choices, optional ones and lists. Uses `AnyTransition` for how a view
// comes and goes, and `Node.leave` to keep it until its way out is over.
//
// Main parts, in order: `Coming`, which makes such content, the way in and out of its parts, and `comings`, which adds
// those on their way out.

/// Content that is there now and may not have been before, or not be later.
private struct Coming<Content: View>: View, ListShaped {
    nonisolated static var isList: Bool { return SwiftUI.isList(Content.self) }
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
            entries: { [unowned way] in way.entries(view.value.identity) }, preferences: content.preferences)
    }
}

/// The transitions of some content, one for each of its parts.
private final class WayInAndOut {
    var inputs: _ViewInputs?
    var content = _ViewOutputs.none
    private var parts: [PartKey: (transition: AnyTransition, content: ChangedContent, shown: _ViewOutputs)] = [:]
    private var lastPlaces: [PartKey: Place] = [:]
    private var isLeaving = false
    /// Counts the ways out, as a new one may begin before the last is over.
    private var tries = 0

    private func show(_ index: PartKey, _ transition: AnyTransition, _ phase: TransitionPhase, _ inputs: _ViewInputs) {
        let part = parts[index]?.content ?? ChangedContent()
        part.made = { [unowned self] _, _ in
            _ViewOutputs { [unowned self] in
                content.entries().known().filter { $0.key == index }.map { $0.item }
            }
        }
        let node = inputs.node.child("transition \(index)", ChangedContent.self)
        parts[index] = (transition, part, transition.made(phase, inputs.at(node), part))
    }

    /// Shows new content on its way in, if the change has it come in one.
    func begin() {
        guard let inputs else { return }
        let transaction = inputs.transaction
        for (index, item) in content.entries().known() {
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
        let ways = content.entries().known().map { ($0.key, $0.item.trait(TransitionTraitKey.self)) }
        guard ways.contains(where: { $1.isMoving(transaction) }) else { return false }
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
        for (index, transition) in ways where transition.isMoving(transaction) {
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

    func entries(_ identity: AnyHashable?) -> [ListEntry] {
        let entries = content.entries()
        // What was never on the screen has nothing to go away with.
        if isLeaving { return entries.known().map { ListEntry.part(dressed($0.key, $0.item, identity)) } }
        return entries.changing { [unowned self] key, item in dressed(key, item, identity) }
    }

    /// A part as it is on its way, or stays.
    private func dressed(_ key: PartKey, _ item: Item, _ identity: AnyHashable?) -> Item {
        let isLeaving = isLeaving
        var shown = parts[key]?.shown.items().first ?? item
        shown.traits = item.traits
        shown.isLeaving = isLeaving || item.isLeaving
        shown.identities = item.identities + (identity.map { [$0] } ?? [])
        shown.section = item.section
        return shown.placed { [unowned self] whole, look, host, place in
            if !isLeaving {
                lastPlaces[key] = whole
                if let identity { inputs?.around.scrolled?.note(identity, whole.rectangle, look, host) }
            }
            place(isLeaving ? lastPlaces[key] ?? whole : whole, look, host)
        }
    }
}

/// Makes content that may come and go, at place `key`.
func coming<Content: View>(
    _ content: Content, _ key: AnyHashable, _ inputs: _ViewInputs, _ identity: AnyHashable? = nil
) -> _ViewOutputs { return coming(key, inputs, identity) { _ in content } }

/// The same for content that is only found out when it is made.
func coming<Content: View>(
    _ key: AnyHashable, _ inputs: _ViewInputs, _ identity: AnyHashable?, _ content: @escaping (Node) -> Content
) -> _ViewOutputs {
    return listed(key, inputs, identity, isList: isList(Content.self)) { [unowned node = inputs.node] inputs in
        make(Coming(content: content(node), identity: identity), key, inputs)
    }
}

/// All of `outputs`, which `coming` made, over those now on their way out.
func comings(_ outputs: [_ViewOutputs], _ inputs: _ViewInputs) -> _ViewOutputs {
    let all = _ViewOutputs.joined(outputs)
    return _ViewOutputs(
        entries: { [unowned node = inputs.node] in node.leaving.flatMap { $0.outputs.entries() } + all.entries() },
        preferences: all.preferences)
}
