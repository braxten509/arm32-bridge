// Instructions and tools written like views, read anew before each turn.
//
// Used by dynamic sessions and dynamic profiles.
// Uses instructions and tools.
//
// Main parts, in order: the protocol and builder, the composing types, lifecycle calls, then the walk.

import Foundation

public protocol DynamicInstructions {
    associatedtype Body: DynamicInstructions
    @DynamicInstructionsBuilder var body: Self.Body { get }
}

/// A part that wants to hear when it joins a session's turns or leaves them.
struct Lifecycle: Sendable {
    let name: String
    let appeared: Bool
    let action: @Sendable () async -> Void
}

/// What a walk over dynamic instructions collects.
struct CollectedInstructions {
    var instructions = Instructions(pieces: [])
    var tools: [any Tool] = []
    var lifecycles: [Lifecycle] = []
}

/// The kinds that hold something themselves instead of having a body.
protocol InstructionsLeaf {
    func collect(into result: inout CollectedInstructions)
}

func collect(_ value: any DynamicInstructions, into result: inout CollectedInstructions) {
    if let leaf = value as? any InstructionsLeaf {
        leaf.collect(into: &result)
        return
    }
    func body<Value: DynamicInstructions>(_ value: Value) {
        if Value.Body.self != Never.self {
            collect(value.body, into: &result)
        }
    }
    body(value)
}

@resultBuilder
public struct DynamicInstructionsBuilder {
    public static func buildExpression<T>(_ expression: T) -> some DynamicInstructions where T: Tool {
        ToolLeaf(tool: expression)
    }

    @_alwaysEmitIntoClient
    public static func buildExpression<T>(_ expression: T) -> T where T: DynamicInstructions {
        expression
    }

    @_alwaysEmitIntoClient
    public static func buildExpression(
        _ tools: [any Tool]
    ) -> DynamicInstructionsForEach<[any Tool], String, AnyDynamicInstructions> {
        DynamicInstructionsForEach(tools, id: \.name) { tool in
            AnyDynamicInstructions(Self.buildExpression(tool))
        }
    }

    @_disfavoredOverload
    @_alwaysEmitIntoClient
    public static func buildBlock<each Content>(
        _ contents: repeat each Content
    ) -> TupleDynamicInstructions<repeat each Content> where repeat each Content: DynamicInstructions {
        TupleDynamicInstructions(repeat each contents)
    }

    @_alwaysEmitIntoClient
    public static func buildBlock<T>(_ content: T) -> T where T: DynamicInstructions {
        content
    }

    @_alwaysEmitIntoClient
    public static func buildBlock() -> EmptyDynamicInstructions {
        EmptyDynamicInstructions()
    }

    @_alwaysEmitIntoClient
    public static func buildEither<TrueContent, FalseContent>(
        first content: TrueContent
    ) -> ConditionalDynamicInstructions<TrueContent, FalseContent>
    where TrueContent: DynamicInstructions, FalseContent: DynamicInstructions {
        ConditionalDynamicInstructions(.trueContent(content))
    }

    @_alwaysEmitIntoClient
    public static func buildEither<TrueContent, FalseContent>(
        second content: FalseContent
    ) -> ConditionalDynamicInstructions<TrueContent, FalseContent>
    where TrueContent: DynamicInstructions, FalseContent: DynamicInstructions {
        ConditionalDynamicInstructions(.falseContent(content))
    }

    @_alwaysEmitIntoClient
    public static func buildOptional<Content>(_ content: Content?) -> Content? where Content: DynamicInstructions {
        content
    }

    @_alwaysEmitIntoClient
    public static func buildLimitedAvailability(_ content: some DynamicInstructions) -> AnyDynamicInstructions {
        AnyDynamicInstructions(content)
    }
}

private struct ToolLeaf: DynamicInstructions, InstructionsLeaf {
    let tool: any Tool

    var body: Never {
        fatalError("A tool has no body.")
    }

    func collect(into result: inout CollectedInstructions) {
        result.tools.append(tool)
    }
}

private struct TextLeaf: DynamicInstructions, InstructionsLeaf {
    let instructions: Instructions

    var body: Never {
        fatalError("Instructions have no body.")
    }

    func collect(into result: inout CollectedInstructions) {
        result.instructions.pieces += instructions.pieces
    }
}

extension Instructions: DynamicInstructions {
    public var body: some DynamicInstructions {
        TextLeaf(instructions: self)
    }
}

public struct AnyDynamicInstructions: DynamicInstructions, InstructionsLeaf {
    private let held: any DynamicInstructions

    public init(_ dynamicInstructions: any DynamicInstructions) {
        held = dynamicInstructions
    }

    public var body: Never {
        fatalError("Erased instructions have no body of their own.")
    }

    func collect(into result: inout CollectedInstructions) {
        FoundationModels.collect(held, into: &result)
    }
}

extension AnyDynamicInstructions {
    @_alwaysEmitIntoClient
    public init(erasing dynamicInstructions: some DynamicInstructions) {
        self.init(dynamicInstructions)
    }
}

public struct TupleDynamicInstructions<each Content>: DynamicInstructions, InstructionsLeaf
where repeat each Content: DynamicInstructions {
    public typealias Body = Never
    private let contents: (repeat each Content)

    public init(_ contents: repeat each Content) {
        self.contents = (repeat each contents)
    }

    public var body: Never {
        fatalError("A tuple has no body.")
    }

    func collect(into result: inout CollectedInstructions) {
        for content in repeat each contents {
            FoundationModels.collect(content, into: &result)
        }
    }
}

public struct ConditionalDynamicInstructions<TrueContent, FalseContent>: DynamicInstructions, InstructionsLeaf
where TrueContent: DynamicInstructions, FalseContent: DynamicInstructions {
    public enum Branch {
        case trueContent(TrueContent)
        case falseContent(FalseContent)
    }

    private let branch: Branch

    public init(_ branch: Branch) {
        self.branch = branch
    }

    public var body: Never {
        fatalError("A branch has no body.")
    }

    func collect(into result: inout CollectedInstructions) {
        switch branch {
        case .trueContent(let content): FoundationModels.collect(content, into: &result)
        case .falseContent(let content): FoundationModels.collect(content, into: &result)
        }
    }
}

extension Optional: DynamicInstructions where Wrapped: DynamicInstructions {
    public var body: Never {
        fatalError("An optional has no body.")
    }
}

extension Optional: InstructionsLeaf where Wrapped: DynamicInstructions {
    func collect(into result: inout CollectedInstructions) {
        if let value = self {
            FoundationModels.collect(value, into: &result)
        }
    }
}

extension Never: DynamicInstructions {
    public typealias Body = Never

    public var body: Never {
        fatalError("There is no such value.")
    }
}

public struct EmptyDynamicInstructions: DynamicInstructions, Sendable, InstructionsLeaf {
    public init() {}

    public var body: Never {
        fatalError("Nothing has no body.")
    }

    func collect(into result: inout CollectedInstructions) {}
}

public struct DynamicInstructionsGroup<Content>: DynamicInstructions, InstructionsLeaf
where Content: DynamicInstructions {
    public typealias Body = Never
    private let content: Content

    public init(@DynamicInstructionsBuilder content: () -> Content) {
        self.content = content()
    }

    public var body: Never {
        fatalError("A group has no body of its own.")
    }

    func collect(into result: inout CollectedInstructions) {
        FoundationModels.collect(content, into: &result)
    }
}

public struct DynamicInstructionsForEach<Data, ID, Content>: DynamicInstructions, InstructionsLeaf
where Data: RandomAccessCollection, ID: Hashable, Content: DynamicInstructions {
    public typealias Body = Never
    private let data: Data
    private let content: (Data.Element) -> Content

    public init(
        _ data: Data, id: KeyPath<Data.Element, ID>,
        @DynamicInstructionsBuilder content: @escaping (Data.Element) -> Content
    ) {
        self.data = data
        self.content = content
    }

    public var body: Never {
        fatalError("A list has no body of its own.")
    }

    func collect(into result: inout CollectedInstructions) {
        for element in data {
            FoundationModels.collect(content(element), into: &result)
        }
    }
}

extension DynamicInstructionsForEach where ID == Data.Element.ID, Data.Element: Identifiable {
    public init(_ data: Data, @DynamicInstructionsBuilder content: @escaping (Data.Element) -> Content) {
        self.init(data, id: \Data.Element.id, content: content)
    }
}

private struct LifecycleInstructions<Content: DynamicInstructions>: DynamicInstructions, InstructionsLeaf {
    let content: Content
    let appeared: Bool
    let action: @Sendable () async -> Void

    var body: Never {
        fatalError("A lifecycle call has no body.")
    }

    func collect(into result: inout CollectedInstructions) {
        // Parts are told apart by their type and their place among the lifecycle calls.
        let name = "\(Content.self) \(appeared) \(result.lifecycles.count)"
        result.lifecycles.append(Lifecycle(name: name, appeared: appeared, action: action))
        FoundationModels.collect(content, into: &result)
    }
}

extension DynamicInstructions {
    public typealias Group = DynamicInstructionsGroup
    public typealias ForEach = DynamicInstructionsForEach
    public typealias SessionProperty = LanguageModelSession.SessionProperty
    public typealias SessionState = LanguageModelSession.SessionState
    public typealias SessionBinding = LanguageModelSession.SessionBinding

    public func onActivate(
        @_inheritActorContext perform action: sending @escaping @isolated(any) () async -> Void
    ) -> some DynamicInstructions {
        let held = UnsafeBox(action)
        return LifecycleInstructions(content: self, appeared: true, action: { await held.value() })
    }

    public func onDeactivate(
        @_inheritActorContext perform action: sending @escaping @isolated(any) () async -> Void
    ) -> some DynamicInstructions {
        let held = UnsafeBox(action)
        return LifecycleInstructions(content: self, appeared: false, action: { await held.value() })
    }
}
