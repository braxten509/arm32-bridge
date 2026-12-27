// Applies section margins without opening rows that are off screen.
//
// Used by lists and by views that set section margins.
// Uses section marks to carry the same margins to every row in the section.
//
// Main parts, in order: the modifier, margin lookup, and section gaps.

import CoreGraphics

private struct SectionMarginsKey: ContainerValueKey {
    static let defaultValue: [Edge: CGFloat] = [:]
}

extension ContainerValues {
    var listMargins: [Edge: CGFloat] {
        get { return self[SectionMarginsKey.self] }
        set { self[SectionMarginsKey.self] = newValue }
    }
}

private struct ListSectionMarginsModifier: ViewModifier {
    let edges: Edge.Set
    let length: CGFloat?
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let change = { (container: inout ContainerValues) in
            for edge in Edge.allCases where value.edges.contains(Edge.Set(edge)) {
                container.listMargins[edge] = value.length
            }
        }
        var inside = inputs
        inside.around.sectionValues.append(SectionValues.kept(inputs.node, change))
        return body(_Graph(), inside)
    }
}

extension View {
    nonisolated public func listSectionMargins(_ edges: Edge.Set = .all, _ length: CGFloat?) -> some View {
        return modifier(ListSectionMarginsModifier(edges: edges, length: length))
    }
}

func applySectionMargins(_ entries: [ListEntry]) -> [ListEntry] {
    var placed: [ListEntry] = []
    var previous: SectionMark?
    func gap(_ length: CGFloat?) {
        guard let length, length.isFinite, length > 0 else { return }
        placed.append(.part(Item(
            size: { CGSize(width: $0.width ?? 0, height: length) }, place: { _, _, _ in })))
    }
    for entry in entries {
        let section: SectionMark?
        switch entry {
        case let .part(item): section = item.section?.mark
        case let .later(item): section = item.section?.mark
        }
        if section !== previous {
            gap(previous?.containerValues.listMargins[.bottom])
            gap(section?.containerValues.listMargins[.top])
            previous = section
        }
        placed.append(entry)
    }
    gap(previous?.containerValues.listMargins[.bottom])
    return placed
}
