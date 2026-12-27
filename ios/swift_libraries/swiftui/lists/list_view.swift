// Shows lists whose rows are made as they come into view.
//
// Used by list styles and compact tables.
// Uses the lazy layout, scroll area, and list row traits.
//
// Main parts, in order: selection, the public view, and the scrolled rows.

import UIKit

enum ListSelection<Value: Hashable> {
    case none
    case single(Binding<Value?>)
    case multiple(Binding<Set<Value>>)

    var menuIdentities: Set<AnyHashable> {
        switch self {
        case .none: return []
        case let .single(binding): return Set(binding.wrappedValue.map { [AnyHashable($0)] } ?? [])
        case let .multiple(binding): return Set(binding.wrappedValue.map { AnyHashable($0) })
        }
    }

    func contains(_ value: Value) -> Bool {
        switch self {
        case .none: return false
        case let .single(binding): return binding.wrappedValue == value
        case let .multiple(binding): return binding.wrappedValue.contains(value)
        }
    }

    func action(_ value: Value, editing: Bool) -> (() -> Void)? {
        switch self {
        case .none: return nil
        case let .single(binding): return { binding.wrappedValue = editing && contains(value) ? nil : value }
        case let .multiple(binding):
            return {
                if !editing { binding.wrappedValue = [value] }
                else if contains(value) { binding.wrappedValue.remove(value) }
                else { binding.wrappedValue.insert(value) }
            }
        }
    }
}

nonisolated public struct List<SelectionValue: Hashable, Content: View>: View {
    let content: Content
    let selection: ListSelection<SelectionValue>

    init(_ selection: ListSelection<SelectionValue>, content: Content) {
        self.selection = selection
        self.content = content
    }

    public init(selection: Binding<Set<SelectionValue>>?, @ViewBuilder content: () -> Content) {
        self.init(selection.map(ListSelection.multiple) ?? .none, content: content())
    }

    public init(selection: Binding<SelectionValue?>?, @ViewBuilder content: () -> Content) {
        self.init(selection.map(ListSelection.single) ?? .none, content: content())
    }

    @_disfavoredOverload
    public init(selection: Binding<SelectionValue>, @ViewBuilder content: () -> Content) {
        self.init(.single(Binding(selection)), content: content())
    }

    public var body: some View {
        StyledList(content: content, selection: selection)
    }
}

extension List where SelectionValue == Never {
    nonisolated public init(@ViewBuilder content: () -> Content) {
        self.init(.none, content: content())
    }
}

private nonisolated struct StyledList<Content: View, Value: Hashable>: View {
    let content: Content
    let selection: ListSelection<Value>
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        return inputs.environment.currentListStyle.show(AnyView(value.content), value.selection, inputs)
    }
}

func makeList<Value: Hashable>(
    _ content: AnyView, _ selection: ListSelection<Value>, _ appearance: ListAppearance, _ inputs: _ViewInputs
) -> _ViewOutputs {
    return make(ScrolledContent(
        axes: .vertical, content: ListRows(content: content, selection: selection, style: appearance)
    ) { settings in
        if inputs.environment.refresh != nil { settings.verticalBounce = .always }
    }, "list scroll", inputs)
}

private nonisolated struct ListRows<Value: Hashable>: View {
    let content: AnyView
    let selection: ListSelection<Value>
    let style: ListAppearance
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        let node = inputs.node
        let lines = node.kept["lines"] as? LazyLines ?? LazyLines(node)
        let drawing = node.kept["rows"] as? ListRowDrawing ?? ListRowDrawing()
        node.kept["lines"] = lines
        node.kept["rows"] = drawing
        lines.markRebuilt()

        let area = inputs.around.scrolled
        var environment = inputs.environment
        environment.editMode = listEditMode(inputs)
        area?.view.backgroundColor = environment.scroll.isShowingBackground == .hidden
            ? .clear : (value.style.isGrouped ? .systemGroupedBackground : .systemBackground)
        updateListRefresh(area, node, environment.refresh)

        var inside = inputs
        (inside.around.isListed, inside.around.isLazy) = (true, true)
        inside.environment = environment
        inside.environment[IsInListKey.self] = true
        let made = make(value.content, "rows", inside)
        let editing = environment.editMode?.wrappedValue.isEditing == true
        let lineStyle = LineStyle(
            axis: .vertical, spacing: 0, alignment: .leading,
            pinned: value.style == .plain ? .sectionHeaders : [], columns: nil)
        return _ViewOutputs(
            items: {
                let entries = listedSections(made.entries())
                let rows = entries.changing { key, row in
                    let identity = selectionIdentity(row, Value.self)
                    let enabled = environment.isEnabled && row.trait(IsSelectionEnabledTraitKey.self)
                    let action = enabled ? identity.flatMap { value.selection.action($0, editing: editing) } : nil
                    let decorated = drawing.row(
                        row, key, value.style, inputs, selected: identity.map(value.selection.contains) ?? false,
                        action: action, editing: editing)
                    return onMain {
                        let contextual = listSelectionMenu(
                            decorated, key, inputs, identity: identity, selection: value.selection)
                        let swiping = listSwiping(contextual, key, inputs)
                        return editing ? listMoving(swiping, key, inputs, handle: false) : swiping
                    }
                }
                let item = lines.item(lineStyle, applySectionMargins(rows), inputs, isMarking: true, estimate: 44)
                return [listIndex(entries, item: item, inputs: inputs)]
            }, preferences: made.preferences)
    }
}

struct IsInListKey: EnvironmentKey { static let defaultValue = false }

private func selectionIdentity<Value: Hashable>(_ row: Item, _ type: Value.Type) -> Value? {
    guard (row.section?.role ?? .content) == .content else { return nil }
    if case let .tagged(tag) = row.trait(TagValueTraitKey<Value>.self) { return tag }
    return row.identities.lazy.compactMap { $0.base as? Value }.first
}

private func listedSections(_ entries: [ListEntry]) -> [ListEntry] {
    return entries.compactMap { entry in
        let section: SectionPlace?
        switch entry {
        case let .part(item): section = item.section
        case let .later(later): section = later.section
        }
        if let section, section.role != .header, section.mark.isExpanded?.wrappedValue == false { return nil }
        if case var .part(item) = entry, let section, section.role == .header {
            item.identities.append(AnyHashable(ListSectionIdentity(number: section.mark.number)))
            return .part(item)
        }
        if case let .later(later) = entry { return .later(later.opening(listedSections)) }
        return entry
    }
}
