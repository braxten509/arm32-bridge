// Views that a program gets one by one, to put each where it likes.
//
// Used by `_VariadicView_Children`, and by the newer `Subview` and sections. Uses `LaterView`: the views are kept
// where they were written, but take their settings from where they are shown.
//
// Main parts, in order: `PickedView`, and `PickedViews`, which gathers them and tells when they change.

/// One of several views that were made elsewhere.
struct PickedView {
    let key: PartKey
    let item: Item
    /// The views they are all from.
    fileprivate let made: _ViewOutputs
    fileprivate let later: LaterView?

    /// What a list of data or the program calls it, or else its place.
    var identity: AnyHashable { return item.identities.first ?? AnyHashable(key) }

    /// Shows it as the view of `inputs`.
    func show(_ inputs: _ViewInputs) -> _ViewOutputs {
        let node = inputs.node
        if let shown = later?.node() {
            var environment = inputs.environment
            later?.settingChanges.forEach { $0(&environment) }
            shown.placement = (environment, inputs.around)
            shown.again?(environment)
            node.wentAway = { [weak shown] in shown?.setAway(true) }
            node.cameBack = { [weak shown] in shown?.setAway(false) }
            node.atEnd { [weak shown] in if shown?.isGone == false { shown?.setAway(true) } }
            if !node.isAway { shown.setAway(false) }
        }
        let (key, traits) = (key, item.traits)
        return _ViewOutputs(
            items: {
                guard var item = made.entries().known().first(where: { $0.key == key })?.item else { return [] }
                item.traits = traits
                return [item]
            }, preferences: { [later] in later?.node()?.outputs.preferences($0) ?? [] })
    }

    /// The same with other things said about it.
    func saying(_ traits: [ObjectIdentifier: Any]) -> PickedView {
        var item = item
        item.traits = traits
        return PickedView(key: key, item: item, made: made, later: later)
    }
}

/// Gathers the views that `body` makes, and shows what `use` makes of them; again when there are others.
func picking<Shown: View>(
    _ inputs: _ViewInputs, _ body: (_ViewInputs) -> _ViewOutputs, _ use: @escaping ([PickedView]) -> Shown
) -> _ViewOutputs {
    let node = inputs.node
    let gathered = gather(inputs, body)
    var last = gathered()
    let show = { [unowned node] in make(node.reading { use(last) }, 0, inputs) }
    let first = show()
    return _ViewOutputs(
        entries: { [unowned node] in
            let now = gathered()
            if now.map({ $0.key }) != last.map({ $0.key }) {
                last = now
                _ = show()
            }
            return node.outputsOfChild(0).entries()
        }, preferences: first.preferences)
}

/// The views that `body` makes, each kept off the screen until it is shown somewhere.
func gather(_ inputs: _ViewInputs, _ body: (_ViewInputs) -> _ViewOutputs) -> () -> [PickedView] {
    let holder = inputs.node.child("picked", PickedView.self)
    var inside = inputs.at(holder)
    holder.environment = inputs.environment
    (inside.around.isLazy, inside.around.isListed, inside.around.settingChanges) = (true, true, [])
    inside.around.gatherer = holder.number
    let made = holder.remaking { body(inside) }
    return { views(made, made.entries(), nil, nil) }
}

private func views(
    _ made: _ViewOutputs, _ entries: [ListEntry], _ later: LaterView?, _ section: SectionPlace?
) -> [PickedView] {
    return entries.enumerated().flatMap { number, entry -> [PickedView] in
        switch entry {
        case var .part(item):
            item.section = item.section ?? section
            return [PickedView(key: PartKey(view: later?.key, number: number), item: item, made: made, later: later)]
        case let .later(inner): return views(made, inner.openedOut(), inner, inner.section ?? section)
        }
    }
}
