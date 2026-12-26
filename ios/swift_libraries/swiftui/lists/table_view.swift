// Shows table rows with the columns that fit the current layout.
//
// Used by programs with tables.
// Uses list rows for scrolling, editing, and selecting values.
//
// Main parts, in order: the table, its list content, and table styles.

import Foundation
import CoreGraphics

nonisolated public struct Table<Value, Rows: TableRowContent, Columns: TableColumnContent>: View
where Value == Rows.TableRowValue, Value == Columns.TableRowValue {
    let rows: Rows
    let columns: Columns
    let selection: ListSelection<Value.ID>
    let customization: Binding<TableColumnCustomization<Value>>?
    let ordering: TableOrdering?
    public typealias Body = Never

    init(
        rows: Rows, columns: Columns, selection: ListSelection<Value.ID> = .none,
        customization: Binding<TableColumnCustomization<Value>>? = nil, ordering: TableOrdering? = nil
    ) {
        self.rows = rows
        self.columns = columns
        self.selection = selection
        self.customization = customization
        self.ordering = ordering
    }

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        var columns = makeTableColumns(value.columns, _TableColumnInputs(view: inputs)).columns
        let customization = value.customization?.wrappedValue
        let compact = inputs.environment.horizontalSizeClass != .regular
        if !compact {
            columns = columns.filter { column in
                let visibility = column.id.flatMap { customization?[visibility: $0] } ?? .automatic
                return (visibility == .automatic ? column.visibility : visibility) != .hidden
            }
        }
        let headers = !compact && inputs.environment[TableHeaderVisibilityKey.self] != .hidden
        let chosen = compact ? Array(columns.prefix(1)) : columns
        let rows = TableListRows(
            rows: value.rows, columns: chosen, compact: compact, headers: headers, ordering: value.ordering)
        let list = List(value.selection, content: rows)
        return onMain {
            let style = inputs.environment[TableStyleKey.self]
            return showTable(style, TableStyleConfiguration(content: AnyView(list)), inputs)
        }
    }

    public static func _makeViewList(view: _GraphValue<Self>, inputs: _ViewListInputs) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }
}

struct TableOrdering {
    let change: (Any) -> Void

    init<Sort: SortComparator>(_ order: Binding<[Sort]>) {
        change = { value in
            guard var sort = value as? Sort else { return }
            if let first = order.wrappedValue.first {
                sort.order = first.order
                if first == sort { sort.order = sort.order == .forward ? .reverse : .forward }
            }
            order.wrappedValue = [sort]
        }
    }
}

private nonisolated struct TableListRows<Rows: TableRowContent>: View, ListShaped {
    let rows: Rows
    let columns: [TableColumnDisplay]
    let compact: Bool
    let headers: Bool
    let ordering: TableOrdering?
    typealias Body = Never

    static var isList: Bool { return true }

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        let rows = makeTableRows(value.rows, _TableRowInputs(view: inputs, cell: { row in
            if value.compact { return value.columns.first?.cell(row) ?? AnyView(EmptyView()) }
            return AnyView(TableCells(columns: value.columns, row: row, ordering: nil))
        }))
        guard value.headers else { return rows.made }
        let header = TableCells(columns: value.columns, row: nil, ordering: value.ordering)
        return .joined([make(header, "table headings", inputs), rows.made])
    }
}

private struct TableCells: View {
    let columns: [TableColumnDisplay]
    let row: Any?
    let ordering: TableOrdering?

    var body: some View {
        HStack {
            ForEach(columns.indices, id: \.self) { index in
                let column = columns[index]
                cell(column).frame(minWidth: column.width.minimum, idealWidth: column.width.ideal,
                                   maxWidth: column.width.maximum ?? .infinity, alignment: column.alignment.alignment)
            }
        }
    }

    @ViewBuilder private func cell(_ column: TableColumnDisplay) -> some View {
        if let row { column.cell(row) }
        else if let ordering, let sort = column.sort {
            Button(action: { ordering.change(sort) }) { column.label }
        } else { column.label }
    }
}

@preconcurrency @MainActor
public protocol TableStyle {
    typealias Configuration = TableStyleConfiguration
    associatedtype Body: View
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

public struct TableStyleConfiguration {
    let content: AnyView
}

nonisolated public struct AutomaticTableStyle: TableStyle {
    public init() {}

    @MainActor public func makeBody(configuration: Configuration) -> some View {
        configuration.content.listStyle(.plain)
    }
}

nonisolated public struct InsetTableStyle: TableStyle {
    public init() {}

    @MainActor public func makeBody(configuration: Configuration) -> some View {
        configuration.content.listStyle(.inset)
    }
}

extension TableStyle where Self == AutomaticTableStyle {
    public static var automatic: Self { .init() }
}

extension TableStyle where Self == InsetTableStyle {
    public static var inset: Self { .init() }
}

private struct TableStyleKey: EnvironmentKey {
    static let defaultValue: any TableStyle = AutomaticTableStyle()
}

private struct TableHeaderVisibilityKey: EnvironmentKey {
    static let defaultValue = Visibility.automatic
}

extension View {
    nonisolated public func tableStyle<Style: TableStyle>(_ style: Style) -> some View {
        return environment(\.[setting: SettingKind<TableStyleKey>()], style as any TableStyle)
    }

    nonisolated public func tableColumnHeaders(_ visibility: Visibility) -> some View {
        return environment(\.[setting: SettingKind<TableHeaderVisibilityKey>()], visibility)
    }
}

@MainActor
private func showTable<Style: TableStyle>(
    _ style: Style, _ configuration: TableStyleConfiguration, _ inputs: _ViewInputs
) -> _ViewOutputs {
    return make(inputs.node.reading { style.makeBody(configuration: configuration) }, "table style", inputs)
}
