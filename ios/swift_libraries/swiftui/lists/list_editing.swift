// Lets people select, delete and move rows, and refresh a list.
//
// Used by editable lists, EditButton, and programs with a refresh action.
// Uses bindings for the data and UIKit for pull to refresh.
//
// Main parts, in order: edit mode, edit button, editable rows, and refresh.

import UIKit

public enum EditMode: Hashable, Sendable {
    case inactive
    case transient
    case active

    public var isEditing: Bool { self != .inactive }
}

private struct EditModeKey: EnvironmentKey {
    static let defaultValue: Binding<EditMode>? = nil
}

extension EnvironmentValues {
    public var editMode: Binding<EditMode>? {
        get { self[EditModeKey.self] }
        set { self[EditModeKey.self] = newValue }
    }
}

func listEditMode(_ inputs: _ViewInputs) -> Binding<EditMode> {
    if let mode = inputs.environment.editMode { return mode }
    let stored = inputs.node.updates.listEditMode
    return Binding(location: stored, value: stored.read())
}

nonisolated public struct EditButton: View {
    public init() {}

    public var body: some View { EditModeButton() }
}

private nonisolated struct EditModeButton: View {
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let mode = listEditMode(inputs)
        let title: LocalizedStringKey = mode.wrappedValue.isEditing ? "Done" : "Edit"
        return make(Button(title) {
            withAnimation { mode.wrappedValue = mode.wrappedValue.isEditing ? .inactive : .active }
        }, "edit button", inputs)
    }
}

func boundListRows<Data: MutableCollection & RandomAccessCollection, ID: Hashable, Row: View>(
    _ data: Binding<Data>, id: KeyPath<Data.Element, ID>, content: @escaping (Binding<Data.Element>) -> Row
) -> ForEach<LazyMapSequence<Data.Indices, (Data.Index, ID)>, ID, Row> where Data.Index: Hashable {
    let values = data.wrappedValue
    let indices = values.indices.lazy.map { ($0, values[$0][keyPath: id]) }
    return ForEach(data: indices, content: { content(data[$0.0]) }, identifier: { $0.1 })
}

func editableListRows<Data: MutableCollection & RandomAccessCollection, ID: Hashable, Row: View>(
    _ data: Binding<Data>, id: KeyPath<Data.Element, ID>, actions: EditActions<Data>,
    content: @escaping (Binding<Data.Element>) -> Row
) -> ForEach<IndexedIdentifierCollection<Data, ID>, ID, EditableCollectionContent<Row, Data>>
where Data.Index: Hashable {
    let indices = IndexedIdentifierCollection(base: data.wrappedValue, identifier: { $0[keyPath: id] })
    return ForEach(data: indices, content: { index in
        let row = content(data[index.index])
        var edits = RowEdits(offset: indices.distance(from: indices.startIndex, to: index.index))
        if actions.rawValue & EditActions<Data>.delete.rawValue != 0 {
            edits.delete = {
                guard let current = data.wrappedValue as? any RangeReplaceableCollection,
                    let offset = data.wrappedValue.firstIndex(where: { $0[keyPath: id] == index.id })
                else { return }
                let distance = data.wrappedValue.distance(from: data.wrappedValue.startIndex, to: offset)
                if let remaining = removingListElement(current, distance) as? Data { data.wrappedValue = remaining }
            }
        }
        if actions.rawValue & EditActions<Data>.move.rawValue != 0 {
            edits.move = { destination in
                var current = data.wrappedValue
                guard let offset = current.firstIndex(where: { $0[keyPath: id] == index.id }),
                    (0...current.count).contains(destination)
                else { return }
                current.move(fromOffsets: IndexSet(integer: current.distance(from: current.startIndex, to: offset)),
                             toOffset: destination)
                data.wrappedValue = current
            }
        }
        return EditableCollectionContent(content: row, listEdits: edits)
    }, identifier: { $0.id })
}

private func removingListElement<Data: RangeReplaceableCollection>(_ data: Data, _ offset: Int) -> Data {
    var remaining = data
    remaining.remove(at: remaining.index(remaining.startIndex, offsetBy: offset))
    return remaining
}

public struct RefreshAction: Sendable {
    let action: @Sendable () async -> Void
    public func callAsFunction() async { await action() }
}

private struct RefreshActionKey: EnvironmentKey { static let defaultValue: RefreshAction? = nil }

extension EnvironmentValues {
    public var refresh: RefreshAction? { self[RefreshActionKey.self] }
}

extension View {
    nonisolated public func refreshable(
        @_inheritActorContext action: @escaping @Sendable () async -> Void
    ) -> some View {
        return environment(\.[setting: SettingKind<RefreshActionKey>()], RefreshAction(action: action))
    }
}

@MainActor
private final class ListRefresh: NSObject {
    let control = UIRefreshControl()
    var action: RefreshAction?
    private var task: Task<Void, Never>?

    override init() {
        super.init()
        control.addTarget(self, action: #selector(refresh), for: .valueChanged)
    }

    @objc private func refresh() {
        guard task == nil, let action else { return }
        task = Task { [weak self] in
            await action()
            self?.control.endRefreshing()
            self?.task = nil
        }
    }

    func cancel() {
        task?.cancel()
        control.endRefreshing()
    }
}

func updateListRefresh(_ area: ScrolledArea?, _ node: Node, _ action: RefreshAction?) {
    guard let area else { return }
    onMain {
        if let action {
            let refresh: ListRefresh
            if let kept = node.kept["pull to refresh"] as? ListRefresh {
                refresh = kept
            } else {
                refresh = ListRefresh()
                node.kept["pull to refresh"] = refresh
                node.atEnd { refresh.cancel() }
            }
            refresh.action = action
            area.view.refreshControl = refresh.control
        } else if let refresh = node.kept["pull to refresh"] as? ListRefresh {
            refresh.cancel()
            area.view.refreshControl = nil
        }
    }
}
