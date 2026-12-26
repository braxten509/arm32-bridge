// Moves editable rows when their handles are dragged onto another row.
//
// Used by lists in edit mode.
// Uses UIKit drag and drop and the source collection's move action.
//
// Main parts, in order: drag data, row interactions, and list row setup.

import UIKit

private final class ListMoveGroup {}

private final class ListMoveSource {
    let group: ListMoveGroup
    let collection: Int?
    let from: Int
    let move: (Int) -> Void

    init(group: ListMoveGroup, edits: RowEdits, offset: Int, move: @escaping (Int) -> Void) {
        self.group = group
        self.collection = edits.group
        self.from = offset
        self.move = move
    }
}

@MainActor
private final class ListMoveInteraction: NSObject, UIDragInteractionDelegate, UIDropInteractionDelegate {
    var edits: RowEdits
    let group: ListMoveGroup

    init(_ edits: RowEdits, _ group: ListMoveGroup, _ view: UIView, handle: Bool) {
        self.edits = edits
        self.group = group
        super.init()
        if handle {
            let drag = UIDragInteraction(delegate: self)
            drag.isEnabled = true
            view.addInteraction(drag)
        } else {
            view.addInteraction(UIDropInteraction(delegate: self))
        }
    }

    func dragInteraction(_ interaction: UIDragInteraction, itemsForBeginning session: any UIDragSession)
        -> [UIDragItem] {
        guard let offset = edits.offset, let move = edits.move else { return [] }
        let item = UIDragItem(itemProvider: NSItemProvider(object: NSString(string: "Row")))
        item.localObject = ListMoveSource(group: group, edits: edits, offset: offset, move: move)
        return [item]
    }

    private func source(_ session: any UIDropSession) -> ListMoveSource? {
        guard let source = session.items.first?.localObject as? ListMoveSource,
            source.group === group, source.collection == edits.group else { return nil }
        return source
    }

    func dropInteraction(_ interaction: UIDropInteraction, canHandle session: any UIDropSession) -> Bool {
        return source(session) != nil && edits.offset != nil
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidUpdate session: any UIDropSession)
        -> UIDropProposal {
        return UIDropProposal(operation: source(session) == nil ? .forbidden : .move)
    }

    func dropInteraction(_ interaction: UIDropInteraction, performDrop session: any UIDropSession) {
        guard let source = source(session), let view = interaction.view, let offset = edits.offset else { return }
        let destination = offset + (session.location(in: view).y > view.bounds.middle.y ? 1 : 0)
        guard destination != source.from, destination != source.from + 1 else { return }
        withAnimation { source.move(destination) }
    }
}

@MainActor
func listMoving(_ row: Item, _ key: PartKey, _ inputs: _ViewInputs, handle: Bool) -> Item {
    let edits = row.trait(RowEditsKey.self)
    guard edits.offset != nil else { return row }
    return listMoving(row, key, inputs, edits: edits, handle: handle)
}

@MainActor
func listMoving(_ row: Item, _ key: PartKey, _ inputs: _ViewInputs, edits: RowEdits, handle: Bool) -> Item {
    let node = inputs.node
    let group = node.kept["list move group"] as? ListMoveGroup ?? ListMoveGroup()
    node.kept["list move group"] = group
    let name = handle ? "list move handle" : "list drop row"
    return grouped(row, inputs, "\(name) \(key)") { view in
        let identifier = "\(name) delegate \(key)"
        let interaction = node.kept[identifier] as? ListMoveInteraction
            ?? ListMoveInteraction(edits, group, view, handle: handle)
        interaction.edits = edits
        node.kept[identifier] = interaction
    }
}
