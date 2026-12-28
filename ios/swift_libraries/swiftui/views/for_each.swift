// A view for each element of a program's data.
//
// Used by programs' lists and stacks. Uses `coming`, so that a view keeps its state while its element stays, and
// comes and goes with it.
//
// Main parts, in order: `ForEach`, the ways to make one, and how its views are made.

public struct ForEach<Data: RandomAccessCollection, ID: Hashable, Content> {
    public var data: Data
    public var content: (Data.Element) -> Content
    let identifier: (Data.Element) -> ID
    /// Whether its views are known by the identifiers; those of plain numbers are not.
    var isNamed = true
}

extension ForEach {
    /// For the kits beside SwiftUI whose content can be repeated too.
    @_spi(Kits) public init(
        kitData data: Data, identifier: @escaping (Data.Element) -> ID,
        content: @escaping (Data.Element) -> Content
    ) {
        self.init(data: data, content: content, identifier: identifier)
    }

    @_spi(Kits) public var kitIdentifier: (Data.Element) -> ID { return identifier }

    /// Apple moved this one between two of its libraries, which its full name still tells.
    @usableFromInline
    @_silgen_name("$s7SwiftUI7ForEachVAAE6create_2id7contentACyxq_q0_Gx_s7KeyPathCy7ElementQzq_Gq0_AKctFZ")
    static func create(
        _ data: Data, id: KeyPath<Data.Element, ID>, content: @escaping (Data.Element) -> Content
    ) -> ForEach<Data, ID, Content> {
        return ForEach(data: data, content: content, identifier: { $0[keyPath: id] })
    }
}

extension ForEach where ID == Data.Element.ID, Data.Element: Identifiable {
    @usableFromInline
    static func create(_ data: Data, content: @escaping (Data.Element) -> Content) -> ForEach<Data, ID, Content> {
        return ForEach(data: data, content: content, identifier: { $0.id })
    }
}

extension ForEach where Data == Range<Int>, ID == Int {
    @usableFromInline
    static func create(_ data: Range<Int>, content: @escaping (Int) -> Content) -> ForEach<Data, ID, Content> {
        return ForEach(data: data, content: content, identifier: { $0 }, isNamed: false)
    }
}

extension ForEach: View where Content: View {
    public typealias Body = Never

    nonisolated public init(
        _ data: Data, id: KeyPath<Data.Element, ID>, @ViewBuilder content: @escaping (Data.Element) -> Content
    ) {
        self = .create(data, id: id, content: content)
    }

    nonisolated public static func _makeView(
        view: _GraphValue<ForEach<Data, ID, Content>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makePlacedRows(view.value, inputs) { _, _, rows in rows }
    }

    nonisolated static func makePlacedRows(
        _ list: Self, _ inputs: _ViewInputs, arrange: @escaping (Data, _ViewInputs, [_ViewOutputs]) -> [_ViewOutputs]
    ) -> _ViewOutputs {
        guard let late = list.data as? any LateData else {
            return comings(arrange(list.data, inputs, list.views(of: list.data, inputs)), inputs)
        }
        return list.late(late, inputs, arrange)
    }

    nonisolated private func views(of data: Data, _ inputs: _ViewInputs) -> [_ViewOutputs] {
        return data.enumerated().map { offset, element in
            let identity = AnyHashable(identifier(element))
            let child = coming(identity, inputs, isNamed ? identity : nil) { node in node.reading { content(element) } }
            guard inputs.environment[IsInListKey.self] else { return child }
            return child.changing { item in
                var item = item
                item.traits[ObjectIdentifier(ListRowOffset.self)] = Kept(value: Optional(offset))
                return item
            }
        }
    }

    /// The same for data that is only known now, and that may be other data at a later layout.
    nonisolated private func late<Late: LateData>(
        _ late: Late, _ inputs: _ViewInputs, _ arrange: @escaping (Data, _ViewInputs, [_ViewOutputs]) -> [_ViewOutputs]
    ) -> _ViewOutputs {
        let filled = late.filled(inputs)
        let list = inputs.at(inputs.node.child("list", Data.self))
        list.node.environment = inputs.environment
        var keys: [AnyHashable] = []
        var made = _ViewOutputs.none
        let refresh = { [unowned node = list.node] (isFirst: Bool) in
            let now = filled()
            guard isFirst || now.keys != keys, let data = now.data as? Data else { return }
            keys = now.keys
            made = node.remaking {
                return comings(arrange(data, list, views(of: data, list)), list)
            }
        }
        refresh(true)
        return _ViewOutputs(
            entries: {
                refresh(false)
                return made.entries()
            }, preferences: { made.preferences($0) })
    }
}

extension ForEach where ID == Data.Element.ID, Content: View, Data.Element: Identifiable {
    nonisolated public init(_ data: Data, @ViewBuilder content: @escaping (Data.Element) -> Content) {
        self = .create(data, content: content)
    }
}

extension ForEach where Data == Range<Int>, ID == Int, Content: View {
    nonisolated public init(_ data: Range<Int>, @ViewBuilder content: @escaping (Int) -> Content) {
        self = .create(data, content: content)
    }
}

extension ForEach: ListShaped { static var isList: Bool { return true } }
