// What a view tells the view that holds it: values of the program's own, tags, and names.
//
// Used by programs' views and by pickers, tabs and lists. Uses traits, which each `Item` carries.
//
// Main parts, in order: `ContainerValues`, writing them, tags, traits that are only sometimes written, and `id`.

public protocol ContainerValueKey {
    associatedtype Value
    static var defaultValue: Value { get }
}

public struct ContainerValues {
    private var values: [ObjectIdentifier: Any] = [:]
    fileprivate var traits: [ObjectIdentifier: Any] = [:]

    init() {}

    /// Those that a view was given, along with its tags. What is said closer to the view counts.
    init(of item: Item) {
        item.trait(ContainerValuesTraitKey.self).reversed().forEach { $0(&self) }
        traits = item.traits
    }

    public subscript<Key: ContainerValueKey>(key: Key.Type) -> Key.Value {
        get { return (values[ObjectIdentifier(key)] as? Kept<Key.Value>)?.value ?? Key.defaultValue }
        set { values[ObjectIdentifier(key)] = Kept(value: newValue) }
    }

    public func tag<Tag: Hashable>(for type: Tag.Type) -> Tag? {
        let key = ObjectIdentifier(TagValueTraitKey<Tag>.self)
        guard case let .tagged(tag)? = (traits[key] as? Kept<TagValueTraitKey<Tag>.Value>)?.value else { return nil }
        return tag
    }

    public func hasTag<Tag: Hashable>(_ tag: Tag) -> Bool { return self.tag(for: Tag.self) == tag }
}

/// What to do to a view's container values, the closest to the view first.
struct ContainerValuesTraitKey: _ViewTraitKey {
    static var defaultValue: [(inout ContainerValues) -> Void] { return [] }
}

@frozen
nonisolated public struct _ContainerValueWritingModifier<Value>: ViewModifier {
    public var keyPath: WritableKeyPath<ContainerValues, Value>
    public var value: Value
    public typealias Body = Never
    @export(implementation)
    nonisolated public init(keyPath: WritableKeyPath<ContainerValues, Value>, value: Value) {
        self.keyPath = keyPath
        self.value = value
    }

    public static func _makeView(
        modifier: _GraphValue<_ContainerValueWritingModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (path, value) = (modifier.value.keyPath, modifier.value.value)
        let change = { (values: inout ContainerValues) in values[keyPath: path] = value }
        var inside = inputs
        inside.around.sectionValues.append(SectionValues.kept(inputs.node, change))
        return body(_Graph(), inside).changing { item in
            var changed = item
            let changes = item.trait(ContainerValuesTraitKey.self) + [change]
            changed.traits[ObjectIdentifier(ContainerValuesTraitKey.self)] = Kept(value: changes)
            return changed
        }
    }
}

extension View {
    @export(implementation)
    nonisolated public func containerValue<Value>(
        _ keyPath: WritableKeyPath<ContainerValues, Value>, _ value: Value
    ) -> some View { return modifier(_ContainerValueWritingModifier(keyPath: keyPath, value: value)) }
}

// MARK: Tags

@usableFromInline
package struct TagValueTraitKey<Tag: Hashable>: _ViewTraitKey {
    @usableFromInline
    @frozen
    package enum Value {
        case untagged
        case tagged(Tag)
    }
    @inlinable
    package static var defaultValue: Value { return .untagged }
}

private protocol SomeTag {
    var name: AnyHashable? { get }
}

extension TagValueTraitKey.Value: SomeTag {
    fileprivate var name: AnyHashable? {
        if case let .tagged(tag) = self { return AnyHashable(tag) }
        return nil
    }
}

extension Item {
    /// All that a program may call this part: its tags and its identities.
    var names: [AnyHashable] {
        return identities + traits.values.compactMap { (($0 as? AnyKept)?.anyValue as? SomeTag)?.name }
    }
}

@usableFromInline
package struct IsAuxiliaryContentTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Bool { return false }
}

@frozen
nonisolated public struct _TagTraitWritingModifier<TagValue: Hashable>: ViewModifier {
    public let tag: TagValue
    public let includeOptional: Bool
    public typealias Body = Never
    @export(implementation)
    nonisolated public init(tag: TagValue, includeOptional: Bool) {
        self.tag = tag
        self.includeOptional = includeOptional
    }

    public static func _makeView(
        modifier: _GraphValue<_TagTraitWritingModifier<TagValue>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (tag, hasOptional) = (modifier.value.tag, modifier.value.includeOptional)
        return body(_Graph(), inputs).changing { item in
            var changed = item
            changed.traits[ObjectIdentifier(TagValueTraitKey<TagValue>.self)] =
                Kept(value: TagValueTraitKey<TagValue>.Value.tagged(tag))
            changed.traits[ObjectIdentifier(TagValueTraitKey<TagValue?>.self)] =
                Kept(value: hasOptional ? TagValueTraitKey<TagValue?>.Value.tagged(tag) : .untagged)
            return changed
        }
    }
}

extension View {
    @export(implementation)
    nonisolated public func tag<Tag: Hashable>(_ tag: Tag, includeOptional: Bool = true) -> some View {
        return modifier(_TagTraitWritingModifier(tag: tag, includeOptional: includeOptional))
    }
    @usableFromInline
    @MainActor
    @preconcurrency
    internal func tag<Tag: Hashable>(_ tag: Tag) -> some View {
        return modifier(_TagTraitWritingModifier(tag: tag, includeOptional: false))
    }
    @inlinable
    nonisolated public func _untagged() -> some View { return _trait(IsAuxiliaryContentTraitKey.self, true) }
}

// MARK: Traits now and then

@frozen
nonisolated public struct _ConditionalTraitWritingModifier<Trait: _ViewTraitKey>: ViewModifier {
    public var value: Trait.Value
    public var isEnabled: Bool
    public typealias Body = Never
    @export(implementation)
    nonisolated public init(traitKey: Trait.Type = Trait.self, value: Trait.Value, isEnabled: Bool) {
        self.value = value
        self.isEnabled = isEnabled
    }

    public static func _makeView(
        modifier: _GraphValue<_ConditionalTraitWritingModifier<Trait>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let made = body(_Graph(), inputs)
        guard modifier.value.isEnabled else { return made }
        let value = Kept(value: modifier.value.value)
        return made.changing { item in
            var changed = item
            changed.traits[ObjectIdentifier(Trait.self)] = value
            return changed
        }
    }
}

// MARK: Names

@frozen
nonisolated package struct IDView<Content: View, ID: Hashable>: View {
    @usableFromInline
    internal var content: Content
    @usableFromInline
    internal var id: ID
    @inlinable
    nonisolated package init(_ content: Content, id: ID) {
        self.content = content
        self.id = id
    }
    @usableFromInline
    nonisolated package var body: Never { fatalError("a named view has no body") }

    @usableFromInline
    package static func _makeView(view: _GraphValue<IDView<Content, ID>>, inputs: _ViewInputs) -> _ViewOutputs {
        // Under another name it is another view: the old one goes and a new one comes.
        let name = AnyHashable(view.value.id)
        return comings([coming(view.value.content, name, inputs, name)], inputs)
    }
}

extension IDView: ListShaped { static var isList: Bool { return SwiftUI.isList(Content.self) } }

extension View {
    @inlinable
    nonisolated public func id<ID: Hashable>(_ id: ID) -> some View { return IDView(self, id: id) }
}
