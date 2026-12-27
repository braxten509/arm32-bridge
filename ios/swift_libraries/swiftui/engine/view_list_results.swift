// Combines the results of views made for a list.
//
// Used by view list builders.
// Uses existing entries and preferences so children keep their own state.
//
// Main parts, in order: empty, single, and grouped results.

import AttributeGraph

extension _ViewListOutputs {
    public static func groupViewList<Parent: View, Footer: View>(
        parent: _GraphValue<Parent>, footer: Attribute<Footer>, inputs: _ViewListInputs,
        body: (_Graph, _ViewListInputs) -> Self
    ) -> Self {
        return Self(made: makeViewListSection(parent.value, footer.value, inputs.inputs) { inside in
            body(_Graph(), _ViewListInputs(inputs: inside)).made
        })
    }

    public static func emptyViewList(inputs: _ViewListInputs) -> Self {
        return Self(made: .none)
    }

    public static func unaryViewList<Content: View>(
        view: _GraphValue<Content>, inputs: _ViewListInputs
    ) -> Self {
        return Self(made: Content._makeView(view: view, inputs: inputs.inputs))
    }

    public static func sectionListOutputs(_ sections: [Self], inputs: _ViewListInputs) -> Self {
        return Self(made: .joined(sections.map { $0.made }))
    }

    public static func groupViewListCount<Content: View, Header: View, Footer: View>(
        inputs: _ViewListCountInputs, contentType: Content.Type, headerType: Header.Type, footerType: Footer.Type
    ) -> Int? {
        guard let content = contentType._viewListCount(inputs: inputs),
            let header = headerType._viewListCount(inputs: inputs),
            let footer = footerType._viewListCount(inputs: inputs) else { return nil }
        return header + content + footer
    }
}
