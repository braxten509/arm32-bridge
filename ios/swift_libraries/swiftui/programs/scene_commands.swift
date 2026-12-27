// Collects the command groups declared by a scene.
//
// Used by app scenes and system command menus.
// Uses the view builder and scene environment.
//
// Main parts, in order: command resolution, builders, command groups, and scene modifiers.

@preconcurrency @MainActor
public protocol Commands {
    associatedtype Body: Commands
    @ViewBuilder var body: Body { get }
    nonisolated static func _makeCommands(content: _GraphValue<Self>, inputs: _CommandsInputs) -> _CommandsOutputs
    func _resolve(into resolved: inout _ResolvedCommands)
}

public struct _CommandsInputs {}

public struct _CommandsOutputs {
    let resolved: _ResolvedCommands
}

public struct _ResolvedCommands {
    struct Entry {
        let placement: CommandGroupPlacement?
        let relation: CommandGroupPlacement.Relation
        let title: Text?
        let content: AnyView
    }

    var entries: [Entry] = []

    mutating func add(_ entry: Entry) {
        if entry.relation == .replacing, let placement = entry.placement {
            entries.removeAll { $0.placement == placement }
        }
        entries.append(entry)
    }
}

extension Commands {
    nonisolated public static func _makeCommands(
        content: _GraphValue<Self>, inputs: _CommandsInputs
    ) -> _CommandsOutputs {
        return onMain {
            var resolved = _ResolvedCommands()
            content.value._resolve(into: &resolved)
            return _CommandsOutputs(resolved: resolved)
        }
    }

    public func _resolve(into resolved: inout _ResolvedCommands) { body._resolve(into: &resolved) }
}

/// What a command group adds, asked through the type's own entry point.
func resolvedCommands<Content: Commands>(_ content: Content) -> _CommandsOutputs {
    return onMain {
        var resolved = _ResolvedCommands()
        content._resolve(into: &resolved)
        return _CommandsOutputs(resolved: resolved)
    }
}

extension Commands where Body == Never {
    public var body: Never { fatalError("A command group has no body") }
}

extension Never: Commands {
    public func _resolve(into resolved: inout _ResolvedCommands) {}
}

extension EmptyView: Commands {
    nonisolated public static func _makeCommands(
        content: _GraphValue<EmptyView>, inputs: _CommandsInputs
    ) -> _CommandsOutputs {
        return resolvedCommands(content.value)
    }

    public func _resolve(into resolved: inout _ResolvedCommands) {}
}

nonisolated public struct EmptyCommands: Commands {
    public typealias Body = Never
    public init() {}

    nonisolated public static func _makeCommands(
        content: _GraphValue<EmptyCommands>, inputs: _CommandsInputs
    ) -> _CommandsOutputs {
        return resolvedCommands(content.value)
    }

    nonisolated public func _resolve(into resolved: inout _ResolvedCommands) {}
}

private nonisolated struct CommandList: Commands {
    let commands: [any Commands]
    typealias Body = Never

    @MainActor
    func _resolve(into resolved: inout _ResolvedCommands) {
        for command in commands { command._resolve(into: &resolved) }
    }
}

@resultBuilder
public struct CommandsBuilder {
    public static func buildExpression<Content: Commands>(_ content: Content) -> Content { return content }
    public static func buildBlock() -> EmptyCommands { return EmptyCommands() }
    public static func buildBlock<Content: Commands>(_ content: Content) -> Content { return content }

    public static func buildBlock<each Content: Commands>(_ content: repeat each Content) -> some Commands {
        return ViewBuilder.buildBlock(repeat each content)
    }
}

extension ViewBuilder {
    @_disfavoredOverload
    public static func buildBlock<each Content: Commands>(_ content: repeat each Content) -> some Commands {
        var list: [any Commands] = []
        repeat list.append(each content)
        return CommandList(commands: list)
    }

    @_disfavoredOverload
    public static func buildLimitedAvailability(_ content: any Commands) -> some Commands {
        return CommandList(commands: [content])
    }
}

public struct CommandGroupPlacement: Equatable, Sendable {
    enum Relation: Equatable { case before, after, replacing }
    private let key: String

    public static let appInfo = Self(key: "appInfo")
    public static let appSettings = Self(key: "appSettings")
    public static let systemServices = Self(key: "systemServices")
    public static let appVisibility = Self(key: "appVisibility")
    public static let appTermination = Self(key: "appTermination")
    public static let newItem = Self(key: "newItem")
    public static let saveItem = Self(key: "saveItem")
    public static let importExport = Self(key: "importExport")
    public static let printItem = Self(key: "printItem")
    public static let undoRedo = Self(key: "undoRedo")
    public static let pasteboard = Self(key: "pasteboard")
    public static let textEditing = Self(key: "textEditing")
    public static let textFormatting = Self(key: "textFormatting")
    public static let toolbar = Self(key: "toolbar")
    public static let sidebar = Self(key: "sidebar")
    public static let windowSize = Self(key: "windowSize")
    public static let windowList = Self(key: "windowList")
    public static let singleWindowList = Self(key: "singleWindowList")
    public static let windowArrangement = Self(key: "windowArrangement")
    public static let help = Self(key: "help")
}

nonisolated public struct CommandGroup<Content: View>: Commands {
    private let content: Content
    private let group: CommandGroupPlacement
    private let relation: CommandGroupPlacement.Relation

    nonisolated public init(before group: CommandGroupPlacement, @ViewBuilder addition: () -> Content) {
        (content, self.group, relation) = (addition(), group, .before)
    }

    nonisolated public init(after group: CommandGroupPlacement, @ViewBuilder addition: () -> Content) {
        (content, self.group, relation) = (addition(), group, .after)
    }

    nonisolated public init(replacing group: CommandGroupPlacement, @ViewBuilder addition: () -> Content) {
        (content, self.group, relation) = (addition(), group, .replacing)
    }

    nonisolated public var body: some Commands { return EmptyCommands() }

    nonisolated public static func _makeCommands(
        content: _GraphValue<CommandGroup<Content>>, inputs: _CommandsInputs
    ) -> _CommandsOutputs {
        return resolvedCommands(content.value)
    }

    nonisolated public func _resolve(into resolved: inout _ResolvedCommands) {
        onMain { resolved.add(.init(placement: group, relation: relation, title: nil, content: AnyView(content))) }
    }
}

nonisolated public struct CommandMenu<Content: View>: Commands {
    private let title: Text
    private let content: Content

    nonisolated public init(_ nameKey: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        self.init(Text(nameKey), content: content)
    }

    nonisolated public init(_ name: Text, @ViewBuilder content: () -> Content) {
        title = name
        self.content = content()
    }

    @_disfavoredOverload
    nonisolated public init<Name: StringProtocol>(_ name: Name, @ViewBuilder content: () -> Content) {
        self.init(Text(name), content: content)
    }

    nonisolated public var body: some Commands { return EmptyCommands() }

    nonisolated public func _resolve(into resolved: inout _ResolvedCommands) {
        onMain { resolved.add(.init(placement: nil, relation: .after, title: title, content: AnyView(content))) }
    }
}

struct SceneCommandsKey: EnvironmentKey {
    static let defaultValue = _ResolvedCommands()
}

extension Scene {
    nonisolated public func commands<Content: Commands>(@ViewBuilder content: () -> Content) -> some Scene {
        let commands = content()
        return transformEnvironment(\.[setting: SettingKind<SceneCommandsKey>()]) { resolved in
            onMain { commands._resolve(into: &resolved) }
        }
    }

    nonisolated public func commandsRemoved() -> some Scene {
        return modifier(
            _EnvironmentKeyWritingModifier(
                keyPath: \.[setting: SettingKind<SceneCommandsKey>()], value: _ResolvedCommands()))
    }

    nonisolated public func commandsReplaced<Content: Commands>(@ViewBuilder content: () -> Content) -> some Scene {
        let commands = content()
        return transformEnvironment(\.[setting: SettingKind<SceneCommandsKey>()]) { resolved in
            resolved = _ResolvedCommands()
            onMain { commands._resolve(into: &resolved) }
        }
    }
}

extension Group: Commands where Content: Commands {
    @_implements(Commands, Body) public typealias CommandsBody = Never

    nonisolated public static func _makeCommands(
        content: _GraphValue<Group<Content>>, inputs: _CommandsInputs
    ) -> _CommandsOutputs {
        return resolvedCommands(content.value)
    }

    public func _resolve(into resolved: inout _ResolvedCommands) { content._resolve(into: &resolved) }
}

extension TupleContent: Commands where repeat each Content: Commands {
    @_implements(Commands, Body) public typealias CommandsBody = Never

    nonisolated public static func _makeCommands(
        content: _GraphValue<TupleContent<repeat each Content>>, inputs: _CommandsInputs
    ) -> _CommandsOutputs {
        return resolvedCommands(content.value)
    }

    public func _resolve(into resolved: inout _ResolvedCommands) {
        for part in repeat each content { part._resolve(into: &resolved) }
    }
}

extension _ConditionalContent: Commands where TrueContent: Commands, FalseContent: Commands {
    @_implements(Commands, Body) public typealias CommandsBody = Never

    nonisolated public init(storage: Storage) { self.init(storage) }

    nonisolated public static func _makeCommands(
        content: _GraphValue<_ConditionalContent<TrueContent, FalseContent>>, inputs: _CommandsInputs
    ) -> _CommandsOutputs {
        return resolvedCommands(content.value)
    }

    public func _resolve(into resolved: inout _ResolvedCommands) {
        switch storage {
        case let .trueContent(content): content._resolve(into: &resolved)
        case let .falseContent(content): content._resolve(into: &resolved)
        }
    }
}

extension Optional: Commands where Wrapped: Commands {
    @_implements(Commands, Body) public typealias CommandsBody = Never

    nonisolated public static func _makeCommands(
        content: _GraphValue<Wrapped?>, inputs: _CommandsInputs
    ) -> _CommandsOutputs {
        return resolvedCommands(content.value)
    }

    public func _resolve(into resolved: inout _ResolvedCommands) { self?._resolve(into: &resolved) }
}

@usableFromInline internal class LimitedAvailabilityCommandContentStorageBase {
    let resolve: @MainActor (inout _ResolvedCommands) -> Void

    init<Content: Commands>(_ content: Content) { resolve = { content._resolve(into: &$0) } }
}

@frozen @usableFromInline
nonisolated internal struct LimitedAvailabilityCommandContent: Commands {
    @usableFromInline let storage: LimitedAvailabilityCommandContentStorageBase
    @usableFromInline typealias Body = Never
    public var body: Never { return fatalError("This command has no body") }

    @usableFromInline init<Content: Commands>(erasing commands: Content) {
        storage = LimitedAvailabilityCommandContentStorageBase(commands)
    }

    public static func _makeCommands(content: _GraphValue<Self>, inputs: _CommandsInputs) -> _CommandsOutputs {
        return onMain {
            var resolved = _ResolvedCommands()
            content.value.storage.resolve(&resolved)
            return _CommandsOutputs(resolved: resolved)
        }
    }

    @usableFromInline @MainActor
    func _resolve(into resolved: inout _ResolvedCommands) { storage.resolve(&resolved) }
}

@usableFromInline @MainActor @preconcurrency
internal struct TupleCommandContent<T>: Commands {
    private let value: T

    @usableFromInline init(_ value: T) { self.value = value }
    @usableFromInline var body: Never { return fatalError("A command tuple has no body") }

    @usableFromInline
    nonisolated static func _makeCommands(content: _GraphValue<Self>, inputs: _CommandsInputs) -> _CommandsOutputs {
        return onMain {
            var resolved = _ResolvedCommands()
            content.value._resolve(into: &resolved)
            return _CommandsOutputs(resolved: resolved)
        }
    }

    @usableFromInline func _resolve(into resolved: inout _ResolvedCommands) {
        for case let (_, command as any Commands) in Mirror(reflecting: value).children {
            command._resolve(into: &resolved)
        }
    }
}

nonisolated public struct SidebarCommands: Commands {
    public init() {}
    public var body: some Commands { return EmptyCommands() }
}

nonisolated public struct TextEditingCommands: Commands {
    public init() {}
    public var body: some Commands { return EmptyCommands() }
}

nonisolated public struct TextFormattingCommands: Commands {
    public init() {}
    public var body: some Commands { return EmptyCommands() }
}
