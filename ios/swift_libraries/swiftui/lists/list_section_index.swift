// Shows shortcuts to named sections along the side of a list.
//
// Used by lists with section index labels.
// Uses the same scroll destinations as ScrollViewReader.
//
// Main parts, in order: section labels, lookup, and the index overlay.

import CoreGraphics
import UIKit

struct ListSectionIndexValue: ContainerValueKey {
    static let defaultValue: SectionIndexLabel? = nil
}

extension ContainerValues {
    var listSectionIndexLabel: SectionIndexLabel? {
        get { self[ListSectionIndexValue.self] }
        set { self[ListSectionIndexValue.self] = newValue }
    }
}

struct ListSectionIdentity: Hashable { let number: Int }

private struct IndexedListSection {
    let name: ListSectionIdentity
    let label: SectionIndexLabel
}

func listIndex(_ entries: [ListEntry], item: Item, inputs: _ViewInputs) -> Item {
    guard inputs.environment[ListSectionIndexVisibility.self] != .hidden,
        let area = inputs.around.scrolled else { return item }
    var known: Set<Int> = []
    let labels = entries.compactMap { entry -> IndexedListSection? in
        let section: SectionPlace?
        let labelOnItem: SectionIndexLabel?
        switch entry {
        case let .later(later):
            section = later.section
            labelOnItem = nil
        case let .part(item):
            section = item.section
            labelOnItem = item.trait(SectionIndexLabelKey.self)
        }
        guard let mark = section?.mark,
            let label = mark.containerValues.listSectionIndexLabel ?? labelOnItem,
            known.insert(mark.number).inserted else { return nil }
        return IndexedListSection(name: ListSectionIdentity(number: mark.number), label: label)
    }
    guard !labels.isEmpty else { return item }
    return item.placed { whole, look, host, place in
        place(whole, look, host)
        let visible = look.laidOut(area.visible(in: host))
        let height = min(visible.size.height / CGFloat(labels.count), 18)
        guard height > 0 else { return }
        let top = visible.middle.y - height * CGFloat(labels.count) / 2
        for (number, section) in labels.enumerated() {
            let key = PartKey(view: nil, number: section.name.number)
            let label = section.label.view.font(.caption2.weight(.semibold)).foregroundStyle(Color.accentColor)
            guard let item = listAccessory(AnyView(label), "section index", key, inputs) else { continue }
            let cell = CGRect(visible.right - 24, top + height * CGFloat(number), 24, height)
            item.place(aligned(item, ProposedViewSize(cell.size), in: cell, .center), look, host)
            let hit = look.real(cell)
            host.touchAreas.append(TouchArea(node: inputs.node, contains: { hit.holds($0) }) {
                .press(down: {}, up: { area.scroll(to: ScrollGoal(place: .view(section.name, .top),
                                                                transaction: .now)) }, cancel: {})
            })
        }
    }
}
