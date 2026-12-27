// Attaches menus, drag providers, selection rules, and drops to table rows.
//
// Used by table row builders and programs that edit tables.
// Uses the same view modifiers that ordinary rows use.
//
// Main parts, in order: modifiers, row actions, and dynamic row actions.

import Foundation
import CoreGraphics
import UniformTypeIdentifiers
import CoreTransferable

@preconcurrency @MainActor
public protocol _TableRowContentModifier {
    associatedtype Body: _TableRowContentModifier
    var body: Body { get }

    nonisolated static func _makeRows(
        modifier: _GraphValue<Self>, inputs: _TableRowInputs,
        body: @escaping (_Graph, _TableRowInputs) -> _TableRowOutputs
    ) -> _TableRowOutputs

    nonisolated static func _tableRowCount(
        inputs: _TableRowInputs, body: @escaping (_TableRowInputs) -> Int?
    ) -> Int?
}

extension _TableRowContentModifier {
    nonisolated public static func _makeRows(
        modifier: _GraphValue<Self>, inputs: _TableRowInputs,
        body: @escaping (_Graph, _TableRowInputs) -> _TableRowOutputs
    ) -> _TableRowOutputs {
        return onMain {
            Body._makeRows(modifier: _GraphValue(modifier.value.body), inputs: inputs, body: body)
        }
    }

    nonisolated public static func _tableRowCount(
        inputs: _TableRowInputs, body: @escaping (_TableRowInputs) -> Int?
    ) -> Int? { return body(inputs) }
}

extension _TableRowContentModifier where Body == Never {
    public var body: Never { return fatalError("a built-in row modifier has no body") }
}

extension Never: _TableRowContentModifier {

    nonisolated public static func _makeRows(
        modifier: _GraphValue<Never>, inputs: _TableRowInputs,
        body: @escaping (_Graph, _TableRowInputs) -> _TableRowOutputs
    ) -> _TableRowOutputs {
        return body(_Graph(), inputs)
    }
}

extension ModifiedContent: TableRowContent where Content: TableRowContent, Modifier: _TableRowContentModifier {
    public typealias TableRowValue = Content.TableRowValue
    public typealias TableRowBody = Never

    @MainActor @preconcurrency public var tableRowBody: Never { return fatalError("A modified row has no body") }

    nonisolated public static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        return Modifier._makeRows(modifier: _GraphValue(content.value.modifier), inputs: inputs) { _, changed in
            makeTableRows(content.value.content, changed)
        }
    }

    nonisolated public static func _tableRowCount(inputs: _TableRowInputs) -> Int? {
        return Modifier._tableRowCount(inputs: inputs, body: Content._tableRowCount)
    }

    nonisolated public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool {
        return Content._containsOutlineSymbol(inputs: inputs)
    }
}

extension ModifiedContent: DynamicTableRowContent
where Content: DynamicTableRowContent, Modifier: _TableRowContentModifier {
    public var data: Content.Data { content.data }
}

private nonisolated struct DecoratedTableCells: _TableRowContentModifier {
    let change: (AnyView, Int) -> AnyView
    typealias Body = Never

    static func _makeRows(
        modifier: _GraphValue<Self>, inputs: _TableRowInputs,
        body: @escaping (_Graph, _TableRowInputs) -> _TableRowOutputs
    ) -> _TableRowOutputs {
        var changed = inputs
        changed.decorate = { view, offset in
            return modifier.value.change(inputs.decorate(view, offset), offset)
        }
        return body(_Graph(), changed)
    }
}

@MainActor @preconcurrency
public struct _ContextMenuTableRowModifier<MenuItems: View>: _TableRowContentModifier {
    let menuItems: MenuItems

    public var body: some _TableRowContentModifier {
        return DecoratedTableCells { view, _ in
            AnyView(view.modifier(TableContextMenu(menu: AnyView(menuItems), preview: nil)))
        }
    }
}

@MainActor @preconcurrency
public struct _ContextMenuPreviewTableRowModifier<MenuItems: View, Preview: View>: _TableRowContentModifier {
    let menuItems: MenuItems
    let preview: Preview

    public var body: some _TableRowContentModifier {
        return DecoratedTableCells { view, _ in
            AnyView(view.modifier(TableContextMenu(menu: AnyView(menuItems), preview: AnyView(preview))))
        }
    }
}

@MainActor @preconcurrency
public struct ItemProviderTableRowModifier: _TableRowContentModifier {
    let provider: (() -> NSItemProvider?)?

    public var body: some _TableRowContentModifier {
        return DecoratedTableCells { view, _ in
            guard let provider else { return view }
            return AnyView(view.onDrag { provider() ?? NSItemProvider() })
        }
    }
}

@MainActor @preconcurrency
public struct _HoverTableRowModifier: _TableRowContentModifier {
    let action: (Bool) -> Void

    public var body: some _TableRowContentModifier {
        return DecoratedTableCells { view, _ in AnyView(view.onHover(perform: action)) }
    }
}

@MainActor @preconcurrency
public struct _TypeSelectEquivalentTableRowModifier: _TableRowContentModifier {
    let text: Text?

    public var body: some _TableRowContentModifier {
        return DecoratedTableCells { view, _ in AnyView(view._trait(TypeSelectEquivalentKey.self, text)) }
    }
}

@MainActor @preconcurrency
public struct OnInsertTableRowModifier: _TableRowContentModifier {
    let types: [UTType]
    let perform: (Int, [NSItemProvider]) -> Void

    public var body: some _TableRowContentModifier {
        return DecoratedTableCells { view, offset in
            AnyView(view.onDrop(of: types, isTargeted: nil) { providers in
                guard !providers.isEmpty else { return false }
                perform(offset, providers)
                return true
            })
        }
    }
}

extension TableRowContent {
    public func contextMenu<Menu: View>(
        @ViewBuilder menuItems: () -> Menu
    ) -> ModifiedContent<Self, _ContextMenuTableRowModifier<Menu>> {
        return ModifiedContent(content: self, modifier: _ContextMenuTableRowModifier(menuItems: menuItems()))
    }

    public func contextMenu<Menu: View, Preview: View>(
        @ViewBuilder menuItems: () -> Menu, @ViewBuilder preview: () -> Preview
    ) -> ModifiedContent<Self, _ContextMenuPreviewTableRowModifier<Menu, Preview>> {
        return ModifiedContent(
            content: self, modifier: _ContextMenuPreviewTableRowModifier(menuItems: menuItems(), preview: preview()))
    }

    public func itemProvider(
        _ action: (() -> NSItemProvider?)?
    ) -> ModifiedContent<Self, ItemProviderTableRowModifier> {
        return ModifiedContent(content: self, modifier: ItemProviderTableRowModifier(provider: action))
    }

    public func onHover(perform action: @escaping (Bool) -> Void) -> some TableRowContent<TableRowValue> {
        return ModifiedContent(content: self, modifier: _HoverTableRowModifier(action: action))
    }

    public func selectionDisabled(_ disabled: Bool = true) -> some TableRowContent<TableRowValue> {
        return ModifiedContent(content: self, modifier: DecoratedTableCells { view, _ in
            AnyView(view.selectionDisabled(disabled))
        })
    }

    public func draggable<Payload: Transferable>(
        _ payload: @autoclosure @escaping () -> Payload
    ) -> some TableRowContent<TableRowValue> {
        return ModifiedContent(content: self, modifier: DecoratedTableCells { view, _ in
            AnyView(view.draggable(payload()))
        })
    }

    public func dropDestination<Payload: Transferable>(
        for payloadType: Payload.Type = Payload.self, action: @escaping ([Payload]) -> Void
    ) -> some TableRowContent<TableRowValue> {
        return ModifiedContent(content: self, modifier: DecoratedTableCells { view, _ in
            AnyView(view.dropDestination(for: payloadType) { values, _ in
                guard !values.isEmpty else { return false }
                action(values)
                return true
            })
        })
    }
}

extension DynamicTableRowContent {
    public func onInsert(
        of supportedContentTypes: [UTType], perform action: @escaping (Int, [NSItemProvider]) -> Void
    ) -> ModifiedContent<Self, OnInsertTableRowModifier> {
        return ModifiedContent(content: self, modifier: OnInsertTableRowModifier(types: supportedContentTypes,
                                                                                 perform: action))
    }

    public func dropDestination<Payload: Transferable>(
        for payloadType: Payload.Type = Payload.self, action: @escaping (Int, [Payload]) -> Void
    ) -> ModifiedContent<Self, OnInsertTableRowModifier> {
        return onInsert(of: [.data, .content, .item]) { offset, providers in
            Task { @MainActor in
                var items: [Payload] = []
                for provider in providers {
                    let item: Payload? = await withCheckedContinuation { continuation in
                        _ = provider.loadTransferable(type: payloadType) {
                            continuation.resume(returning: try? $0.get())
                        }
                    }
                    if let item { items.append(item) }
                }
                if !items.isEmpty { action(offset, items) }
            }
        }
    }
}
