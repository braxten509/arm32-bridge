// Builds table sections with plain or custom headers.
//
// Used by table row builders.
// Uses the section's existing storage and table header row.
//
// Main parts, in order: custom headers, text headers, and unnamed sections.

extension Section where Parent: TableRowContent, Content: TableRowContent, Footer: TableRowContent {
    nonisolated public init<Value, Header>(
        @TableRowBuilder<Value> content: () -> Content, @ViewBuilder header: () -> Header
    ) where Parent == TableHeaderRowContent<Value, Header>, Footer == EmptyTableRowContent<Value>,
        Value == Content.TableRowValue, Header: View {
        self = .create(content: content(), header: Parent(content: header()), footer: Footer())
    }

    nonisolated public init<Value>(
        _ titleKey: LocalizedStringKey, @TableRowBuilder<Value> content: () -> Content
    ) where Parent == TableHeaderRowContent<Value, Text>, Footer == EmptyTableRowContent<Value>,
        Value == Content.TableRowValue {
        self.init(content: content) { Text(titleKey) }
    }

    @_disfavoredOverload
    nonisolated public init<Value, Title: StringProtocol>(
        _ title: Title, @TableRowBuilder<Value> content: () -> Content
    ) where Parent == TableHeaderRowContent<Value, Text>, Footer == EmptyTableRowContent<Value>,
        Value == Content.TableRowValue {
        self.init(content: content) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init<Value>(@TableRowBuilder<Value> content: () -> Content)
    where Parent == EmptyTableRowContent<Value>, Footer == EmptyTableRowContent<Value>,
        Value == Content.TableRowValue {
        self = .create(content: content(), header: Parent(), footer: Footer())
    }
}
