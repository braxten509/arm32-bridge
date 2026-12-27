// Inserts a transient placeholder into a repeated collection.
//
// Used by collections that display an insertion target.
// Uses the same row identities and lazy entries as ForEach.
//
// Main parts, in order: insertion position and placeholder views.

public enum IdentifierPosition<Identifier> {
    case end
    case before(Identifier)
}

extension IdentifierPosition: Equatable where Identifier: Equatable {}
extension IdentifierPosition: Hashable where Identifier: Hashable {}
extension IdentifierPosition: Codable where Identifier: Codable {}

private enum PlaceholderIdentity: Hashable { case insertion }

extension ForEach {
    public struct PlaceholderViews<Placeholder> {
        public var content: ForEach
        public var placeholder: Placeholder
        public var offsetID: IdentifierPosition<ID>?

        public init(content: ForEach, placeholder: Placeholder, offsetID: IdentifierPosition<ID>?) {
            (self.content, self.placeholder, self.offsetID) = (content, placeholder, offsetID)
        }

        public init(content: ForEach, placeholder: Placeholder, index: Data.Index?) {
            let position: IdentifierPosition<ID>? = index.map { index in
                index == content.data.endIndex ? .end : .before(content.identifier(content.data[index]))
            }
            self.init(content: content, placeholder: placeholder, offsetID: position)
        }
    }
}

extension ForEach.PlaceholderViews: View where Content: View, Placeholder: View {
    public typealias Body = Never

    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        return ForEach<Data, ID, Content>.makePlacedRows(value.content, inputs) { data, inside, rows in
            guard let position = value.offsetID else { return rows }
            let offset: Int
            switch position {
            case .end: offset = rows.endIndex
            case let .before(identifier):
                guard let index = data.firstIndex(where: { value.content.identifier($0) == identifier }) else {
                    return rows
                }
                offset = data.distance(from: data.startIndex, to: index)
            }
            var inserted = rows
            inserted.insert(listed(value.placeholder, PlaceholderIdentity.insertion, inside), at: offset)
            return inserted
        }
    }

    nonisolated public static func _makeViewList(view: _GraphValue<Self>, inputs: _ViewListInputs) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }
}

extension ForEach where Content: View {
    nonisolated public func placeholder<Placeholder: View>(
        id: IdentifierPosition<ID>?, @ViewBuilder view: () -> Placeholder
    ) -> some View {
        return PlaceholderViews(content: self, placeholder: view(), offsetID: id)
    }

    nonisolated public func placeholder<Placeholder: View>(
        index: Data.Index?, @ViewBuilder view: () -> Placeholder
    ) -> some View {
        return PlaceholderViews(content: self, placeholder: view(), index: index)
    }
}
