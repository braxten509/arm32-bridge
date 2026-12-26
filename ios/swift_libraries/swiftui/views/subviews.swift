// The views inside of another one, or its sections, for a program that arranges them itself.
//
// Used by programs through `ForEach(subviews:)`, `ForEach(sections:)`, `Group(subviews:)` and `Group(sections:)`.
// Uses `PickedView`, which is one of them.
//
// Main parts, in order: `Subview` and its collections, `SectionConfiguration` and its collections, and the views that
// take another one apart.

nonisolated public struct Subview: View, Identifiable {
    let view: PickedView
    public typealias Body = Never

    public struct ID: Hashable {
        fileprivate let name: AnyHashable
        fileprivate let key: PartKey
    }

    nonisolated public var id: ID { return ID(name: view.identity, key: view.key) }
    nonisolated public var containerValues: ContainerValues { return ContainerValues(of: view.item) }

    public static func _makeView(view: _GraphValue<Subview>, inputs: _ViewInputs) -> _ViewOutputs {
        return view.value.view.show(inputs)
    }

    /// How a holder may size the views it is given.
    public enum ContainerSizingOptions: Sendable {
        case uniform(axis: Axis.Set)
        case variable
    }
}

public struct SubviewsCollection: RandomAccessCollection {
    let views: [PickedView]

    public var startIndex: Int { return 0 }
    public var endIndex: Int { return views.count }
    public func index(after index: Int) -> Int { return index + 1 }
    public func index(before index: Int) -> Int { return index - 1 }
    public subscript(index: Int) -> Subview { return Subview(view: views[index]) }
    public subscript(bounds: Range<Int>) -> SubviewsCollectionSlice {
        return SubviewsCollectionSlice(all: self, bounds: bounds)
    }
}

public struct SubviewsCollectionSlice: RandomAccessCollection {
    fileprivate let all: SubviewsCollection
    fileprivate let bounds: Range<Int>

    public var startIndex: Int { return bounds.lowerBound }
    public var endIndex: Int { return bounds.upperBound }
    public subscript(index: Int) -> Subview { return all[index] }
    public subscript(bounds: Range<Int>) -> SubviewsCollectionSlice {
        return SubviewsCollectionSlice(all: all, bounds: bounds)
    }
}

extension SubviewsCollection: View {
    public typealias Body = Never
    nonisolated public static func _makeView(
        view: _GraphValue<SubviewsCollection>, inputs: _ViewInputs
    ) -> _ViewOutputs { return shown(view.value.map { ($0.id, $0) }, inputs) }
    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? { return nil }
}

extension SubviewsCollectionSlice: View {
    public typealias Body = Never
    nonisolated public static func _makeView(
        view: _GraphValue<SubviewsCollectionSlice>, inputs: _ViewInputs
    ) -> _ViewOutputs { return shown(view.value.map { ($0.id, $0) }, inputs) }
    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? { return nil }
}

extension SubviewsCollection: ListShaped { static var isList: Bool { return true } }
extension SubviewsCollectionSlice: ListShaped { static var isList: Bool { return true } }

// MARK: Sections

/// One section of a view. Views that are in none make up one of their own.
public struct SectionConfiguration: Identifiable {
    fileprivate let mark: SectionMark?
    fileprivate let key: PartKey
    fileprivate let parts: [(role: SectionRole, view: PickedView)]

    public struct ID: Hashable {
        fileprivate let section: Int?
        fileprivate let first: PartKey?
    }

    public var id: ID { return ID(section: mark?.number, first: mark == nil ? key : nil) }
    public var containerValues: ContainerValues { return mark?.containerValues ?? ContainerValues() }
    public var header: SubviewsCollection { return views(.header) }
    public var content: SubviewsCollection { return views(.content) }
    public var footer: SubviewsCollection { return views(.footer) }
    public var actions: Actions { return Actions() }
    var isExpanded: Binding<Bool>? { return mark?.isExpanded }

    private func views(_ role: SectionRole) -> SubviewsCollection {
        return SubviewsCollection(views: parts.filter { $0.role == role }.map { $0.view })
    }

    /// What a section offers to do, beside its header; sections of a phone show none.
    @MainActor
    @preconcurrency
    public struct Actions: View {
        nonisolated init() {}
        @MainActor
        @preconcurrency
        public var body: some View { EmptyView() }
    }

    static func all(_ views: [PickedView]) -> [SectionConfiguration] {
        var sections: [SectionConfiguration] = []
        for view in views {
            let place = view.item.section
            let part = (place?.role ?? .content, view)
            if let last = sections.last, last.mark === place?.mark {
                sections[sections.count - 1] =
                    SectionConfiguration(mark: last.mark, key: last.key, parts: last.parts + [part])
            } else {
                sections.append(SectionConfiguration(mark: place?.mark, key: view.key, parts: [part]))
            }
        }
        return sections
    }
}

public struct SectionCollection: RandomAccessCollection {
    fileprivate let sections: [SectionConfiguration]
    public var startIndex: Int { return 0 }
    public var endIndex: Int { return sections.count }
    public subscript(index: Int) -> SectionConfiguration { return sections[index] }
}

// MARK: Taking a view apart

/// Data that is only known once the view it comes from is made.
protocol LateData {
    func filled(_ inputs: _ViewInputs) -> () -> (data: Self, keys: [AnyHashable])
}

public struct ForEachSubviewCollection<Content: View>: RandomAccessCollection, LateData {
    fileprivate var source: ((_ViewInputs) -> _ViewOutputs)?
    fileprivate var views: [PickedView] = []
    public var startIndex: Int { return 0 }
    public var endIndex: Int { return views.count }
    public subscript(index: Int) -> Subview { return Subview(view: views[index]) }

    func filled(_ inputs: _ViewInputs) -> () -> (data: ForEachSubviewCollection, keys: [AnyHashable]) {
        guard let source else { return { (self, []) } }
        let gathered = gather(inputs, source)
        return {
            let views = gathered()
            return (ForEachSubviewCollection(source: nil, views: views), views.map { AnyHashable($0.key) })
        }
    }
}

public struct ForEachSectionCollection<Content: View>: RandomAccessCollection, LateData {
    fileprivate var source: ((_ViewInputs) -> _ViewOutputs)?
    fileprivate var sections: [SectionConfiguration] = []
    public var startIndex: Int { return 0 }
    public var endIndex: Int { return sections.count }
    public subscript(index: Int) -> SectionConfiguration { return sections[index] }

    func filled(_ inputs: _ViewInputs) -> () -> (data: ForEachSectionCollection, keys: [AnyHashable]) {
        guard let source else { return { (self, []) } }
        let gathered = gather(inputs, source)
        return {
            let views = gathered()
            return (
                ForEachSectionCollection(source: nil, sections: SectionConfiguration.all(views)),
                views.map { AnyHashable($0.key) }
            )
        }
    }
}

extension ForEach {
    public init<Whole: View>(subviews view: Whole, @ViewBuilder content: @escaping (Subview) -> Content)
    where Data == ForEachSubviewCollection<Content>, ID == Subview.ID, Content: View {
        self.init(
            data: ForEachSubviewCollection(source: { listed(view, 0, $0) }), content: content, identifier: { $0.id })
    }

    public init<Whole: View>(sections view: Whole, @ViewBuilder content: @escaping (SectionConfiguration) -> Content)
    where Data == ForEachSectionCollection<Content>, ID == SectionConfiguration.ID, Content: View {
        self.init(
            data: ForEachSectionCollection(source: { listed(view, 0, $0) }), content: content, identifier: { $0.id })
    }
}

/// Shows what `use` makes of the views inside of `whole`.
private struct TakenApart<Whole: View, Shown: View>: View {
    let whole: Whole
    let use: ([PickedView]) -> Shown
    typealias Body = Never
    nonisolated static func _makeView(
        view: _GraphValue<TakenApart<Whole, Shown>>, inputs: _ViewInputs
    ) -> _ViewOutputs { return picking(inputs, { listed(view.value.whole, 0, $0) }, view.value.use) }
}

nonisolated public struct GroupElementsOfContent<Subviews: View, Content: View>: View {
    fileprivate let whole: Subviews
    fileprivate let transform: (SubviewsCollection) -> Content
    nonisolated public var body: some View {
        TakenApart(whole: whole) { [transform] in transform(SubviewsCollection(views: $0)) }
    }
}

nonisolated public struct GroupSectionsOfContent<Sections: View, Content: View>: View {
    fileprivate let whole: Sections
    fileprivate let transform: (SectionCollection) -> Content
    nonisolated public var body: some View {
        TakenApart(whole: whole) { [transform] in
            transform(SectionCollection(sections: SectionConfiguration.all($0)))
        }
    }
}

extension Group {
    public init<Base: View, Result: View>(
        subviews view: Base, @ViewBuilder transform: @escaping (SubviewsCollection) -> Result
    ) where Content == GroupElementsOfContent<Base, Result> {
        self.init(_content: GroupElementsOfContent(whole: view, transform: transform))
    }

    public init<Base: View, Result: View>(
        sections view: Base, @ViewBuilder transform: @escaping (SectionCollection) -> Result
    ) where Content == GroupSectionsOfContent<Base, Result> {
        self.init(_content: GroupSectionsOfContent(whole: view, transform: transform))
    }
}
