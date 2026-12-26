// Keeps editable rows tied to the data they came from.
//
// Used by lists and views that repeat editable rows.
// Uses collection indices, bindings, and the traits of each row.
//
// Main parts, in order: collection edits, stable row indices, and row actions.

import Foundation
import UIKit

#if canImport(UniformTypeIdentifiers)
    import UniformTypeIdentifiers
#endif
#if canImport(CoreTransferable)
    import CoreTransferable
#endif

extension RangeReplaceableCollection {
    public mutating func remove(atOffsets offsets: IndexSet) {
        for offset in offsets.reversed() {
            remove(at: index(startIndex, offsetBy: offset))
        }
    }
}

extension MutableCollection {
    public mutating func move(fromOffsets source: IndexSet, toOffset destination: Int) {
        guard !source.isEmpty else { return }
        let originals = Array(self)
        let moving = source.map { originals[$0] }
        var others = originals.enumerated().compactMap { offset, element in
            return source.contains(offset) ? nil : element
        }
        let insertion = destination - source.filter { $0 < destination }.count
        others.insert(contentsOf: moving, at: insertion)
        for (position, element) in zip(indices, others) { self[position] = element }
    }
}

public struct IndexedIdentifierCollection<Base: Collection, ID: Hashable>: Collection {
    public struct Element {
        let index: Base.Index
        let id: ID
    }

    public typealias Index = Base.Index
    let base: Base
    let identifier: (Base.Element) -> ID

    public var startIndex: Index { return base.startIndex }
    public var endIndex: Index { return base.endIndex }
    public subscript(position: Index) -> Element { return Element(index: position, id: identifier(base[position])) }
    public func index(after position: Index) -> Index { return base.index(after: position) }
}

extension IndexedIdentifierCollection: BidirectionalCollection where Base: BidirectionalCollection {
    public func index(before position: Index) -> Index { return base.index(before: position) }
}

extension IndexedIdentifierCollection: RandomAccessCollection where Base: RandomAccessCollection {
    public func index(_ position: Index, offsetBy distance: Int) -> Index {
        return base.index(position, offsetBy: distance)
    }

    public func distance(from start: Index, to end: Index) -> Int { return base.distance(from: start, to: end) }
}

public struct EditActions<Data>: OptionSet, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static var delete: Self { return Self(rawValue: 1) }
    public static var move: Self { return Self(rawValue: 2) }
    public static var all: Self { return [.delete, .move] }
}

extension EditActions where Data: RangeReplaceableCollection {
    public static var delete: Self { return Self(rawValue: 1) }
    public static var all: Self { return .delete }
}

extension EditActions where Data: MutableCollection {
    public static var move: Self { return Self(rawValue: 2) }
    public static var all: Self { return .move }
}

extension EditActions where Data: MutableCollection & RangeReplaceableCollection {
    public static var all: Self { return [.delete, .move] }
}

public struct ReorderDifference<ItemID, CollectionID> {
    public struct Destination {
        @frozen
        public enum Position {
            case before(ItemID)
            case end
        }

        public var collectionID: CollectionID
        public var position: Position

        public init(position: Position, collectionID: CollectionID) {
            self.collectionID = collectionID
            self.position = position
        }

        public init(position: Position) where CollectionID == ReorderableSingleCollectionIdentifier {
            self.init(position: position, collectionID: ReorderableSingleCollectionIdentifier())
        }
    }

    public var sources: [ItemID]
    public var destination: Destination
}

extension ReorderDifference.Destination.Position: Equatable where ItemID: Equatable {}
extension ReorderDifference.Destination.Position: Hashable where ItemID: Hashable {}
extension ReorderDifference.Destination: Equatable where ItemID: Equatable, CollectionID: Equatable {}
extension ReorderDifference.Destination: Hashable where ItemID: Hashable, CollectionID: Hashable {}
extension ReorderDifference: Equatable where ItemID: Equatable, CollectionID: Equatable {}
extension ReorderDifference: Hashable where ItemID: Hashable, CollectionID: Hashable {}

public struct ReorderableSingleCollectionIdentifier: Hashable, Sendable {}

public protocol DynamicViewContent<Data>: View {
    associatedtype Data: Collection
    var data: Data { get }
}

extension ForEach: DynamicViewContent where Content: View {}

struct RowEdits {
    var offset: Int?
    var group: Int?
    var delete: (() -> Void)?
    var move: ((Int) -> Void)?
    var insert: (([NSItemProvider]) -> Void)?
    var supportedTypes: [String] = []
}

struct ListRowOffset: _ViewTraitKey { static let defaultValue: Int? = nil }

struct RowEditsKey: _ViewTraitKey {
    static let defaultValue = RowEdits()
}

private nonisolated struct EditableRows<Content: DynamicViewContent>: DynamicViewContent {
    let content: Content
    let edit: (inout RowEdits, Int) -> Void
    typealias Body = Never

    var data: Content.Data { return onMain { content.data } }

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let made = make(view.value.content, 0, inputs)
        func changed(_ key: PartKey, _ item: Item) -> Item {
            let offset = item.trait(ListRowOffset.self) ?? key.number
            var item = item
            var edits = item.trait(RowEditsKey.self)
            view.value.edit(&edits, offset)
            edits.offset = offset
            edits.group = edits.group ?? inputs.node.number
            item.traits[ObjectIdentifier(RowEditsKey.self)] = Kept(value: edits)
            guard edits.insert != nil || edits.delete != nil else { return item }
            return grouped(item, inputs, "collection edit \(key)") { view in
                onMain {
                    if let delete = edits.delete, !item.trait(IsDeleteDisabledTraitKey.self),
                        NSClassFromString("UIAccessibilityCustomAction") != nil
                    {
                        view.accessibilityCustomActions = [
                            UIAccessibilityCustomAction(name: NSLocalizedString("Delete", comment: "")) { _ in
                                delete()
                                return true
                            }
                        ]
                    } else {
                        view.accessibilityCustomActions = nil
                    }
                    if NSClassFromString("UIDropInteraction") != nil {
                        let key = "collection insertion \(key)"
                        let receiver =
                            inputs.node.kept[key] as? CollectionDropReceiver
                            ?? CollectionDropReceiver(view)
                        receiver.edits = edits
                        inputs.node.kept[key] = receiver
                    }
                }
            }
        }
        if inputs.environment[IsInListKey.self] {
            return made.changingEach(changed)
        }
        return made.gathering { items in
            items.enumerated().map { offset, item in changed(PartKey(view: nil, number: offset), item) }
        }
    }
}

@MainActor
private final class CollectionDropReceiver: NSObject, UIDropInteractionDelegate {
    var edits = RowEdits()

    init(_ view: UIView) {
        super.init()
        view.addInteraction(UIDropInteraction(delegate: self))
    }

    func dropInteraction(_ interaction: UIDropInteraction, canHandle session: any UIDropSession) -> Bool {
        return edits.insert != nil && session.items.contains { accepts($0.itemProvider) }
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidUpdate session: any UIDropSession)
        -> UIDropProposal
    {
        return UIDropProposal(operation: dropInteraction(interaction, canHandle: session) ? .copy : .forbidden)
    }

    func dropInteraction(_ interaction: UIDropInteraction, performDrop session: any UIDropSession) {
        let providers = session.items.map(\.itemProvider).filter(accepts)
        if !providers.isEmpty { edits.insert?(providers) }
    }

    private func accepts(_ provider: NSItemProvider) -> Bool {
        return edits.supportedTypes.isEmpty
            || edits.supportedTypes.contains { provider.hasItemConformingToTypeIdentifier($0) }
    }
}

extension DynamicViewContent {
    nonisolated public func onDelete(perform action: ((IndexSet) -> Void)?) -> some DynamicViewContent {
        return EditableRows(content: self) { edits, offset in
            edits.delete = action.map { run in { run(IndexSet(integer: offset)) } }
        }
    }

    nonisolated public func onMove(perform action: ((IndexSet, Int) -> Void)?) -> some DynamicViewContent {
        return EditableRows(content: self) { edits, offset in
            edits.move = action.map { run in { run(IndexSet(integer: offset), $0) } }
        }
    }

    public func onInsert(
        of acceptedTypeIdentifiers: [String], perform action: @escaping (Int, [NSItemProvider]) -> Void
    ) -> some DynamicViewContent {
        return EditableRows(content: self) { edits, offset in
            edits.supportedTypes = acceptedTypeIdentifiers
            edits.insert = { action(offset, $0) }
        }
    }

    #if canImport(UniformTypeIdentifiers)
        nonisolated public func onInsert(
            of supportedContentTypes: [UTType], perform action: @escaping (Int, [NSItemProvider]) -> Void
        ) -> some DynamicViewContent {
            return onMain { onInsert(of: supportedContentTypes.map(\.identifier), perform: action) }
        }
    #endif

    #if canImport(CoreTransferable)
        nonisolated public func dropDestination<Payload: Transferable>(
            for payloadType: Payload.Type = Payload.self, action: @escaping ([Payload], Int) -> Void
        ) -> some DynamicViewContent {
            return EditableRows(content: self) { edits, offset in
                edits.insert = { providers in
                    Task { @MainActor in
                        var values: [Payload] = []
                        for provider in providers {
                            let value: Payload? = await withCheckedContinuation { waiting in
                                _ = provider.loadTransferable(type: payloadType) {
                                    waiting.resume(returning: try? $0.get())
                                }
                            }
                            if let value { values.append(value) }
                        }
                        if !values.isEmpty { action(values, offset) }
                    }
                }
            }
        }
    #endif
}

public struct EditableCollectionContent<Content, Data> {
    let content: Content
    var listEdits = RowEdits()
}

extension EditableCollectionContent: View where Content: View {
    @MainActor @preconcurrency
    public var body: some View { return content._trait(RowEditsKey.self, listEdits) }
}
