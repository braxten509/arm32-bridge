// Profiles: dynamic instructions with their own model, settings and callbacks.
//
// Used by dynamic sessions.
// Uses dynamic instructions and generation options.
//
// Main parts, in order: the protocol and its kinds, the builder, modifiers, then the walk.

import Foundation

extension LanguageModelSession {
    public protocol DynamicProfile {
        associatedtype Body: LanguageModelSession.DynamicProfile
        @LanguageModelSession.DynamicProfileBuilder var body: Self.Body { get }
    }

    public struct Profile: LanguageModelSession.DynamicProfile {
        public typealias Body = Never
        private let instructions: AnyDynamicInstructions

        public init(@DynamicInstructionsBuilder _ dynamicInstructions: () -> some DynamicInstructions) {
            instructions = AnyDynamicInstructions(dynamicInstructions())
        }

        public var body: Never {
            fatalError("A profile has no body.")
        }
    }

    public struct AnyDynamicProfile: LanguageModelSession.DynamicProfile {
        public typealias Body = Never
        fileprivate let held: any LanguageModelSession.DynamicProfile

        public init(_ dynamicProfile: any LanguageModelSession.DynamicProfile) {
            held = dynamicProfile
        }

        public var body: Never {
            fatalError("An erased profile has no body of its own.")
        }
    }

    public struct ConditionalDynamicProfile<TrueContent, FalseContent>: LanguageModelSession.DynamicProfile
    where TrueContent: LanguageModelSession.DynamicProfile, FalseContent: LanguageModelSession.DynamicProfile {
        public typealias Body = Never

        @usableFromInline
        internal enum Branch {
            case trueContent(TrueContent)
            case falseContent(FalseContent)
        }

        @usableFromInline
        internal var branch: Branch

        @usableFromInline
        internal init(_ branch: Branch) {
            self.branch = branch
        }

        public var body: Never {
            fatalError("A branch has no body.")
        }
    }

    @resultBuilder
    public struct DynamicProfileBuilder {
        @_alwaysEmitIntoClient
        public static func buildBlock<T>(_ content: T) -> T where T: LanguageModelSession.DynamicProfile {
            content
        }

        @_alwaysEmitIntoClient
        public static func buildEither<TrueContent, FalseContent>(
            first content: TrueContent
        ) -> LanguageModelSession.ConditionalDynamicProfile<TrueContent, FalseContent>
        where TrueContent: LanguageModelSession.DynamicProfile, FalseContent: LanguageModelSession.DynamicProfile {
            LanguageModelSession.ConditionalDynamicProfile(.trueContent(content))
        }

        @_alwaysEmitIntoClient
        public static func buildEither<TrueContent, FalseContent>(
            second content: FalseContent
        ) -> LanguageModelSession.ConditionalDynamicProfile<TrueContent, FalseContent>
        where TrueContent: LanguageModelSession.DynamicProfile, FalseContent: LanguageModelSession.DynamicProfile {
            LanguageModelSession.ConditionalDynamicProfile(.falseContent(content))
        }

        @_alwaysEmitIntoClient
        public static func buildBlock<each Content>(_ contents: repeat each Content) -> Never
        where repeat each Content: LanguageModelSession.DynamicProfile {
            fatalError()
        }

        @_alwaysEmitIntoClient
        public static func buildLimitedAvailability(
            _ component: some LanguageModelSession.DynamicProfile
        ) -> LanguageModelSession.AnyDynamicProfile {
            LanguageModelSession.AnyDynamicProfile(component)
        }
    }

    public protocol DynamicProfileModifier {
        associatedtype Body: LanguageModelSession.DynamicProfile
        @LanguageModelSession.DynamicProfileBuilder func body(content: Self.Content) -> Self.Body
        typealias Content = LanguageModelSession.DynamicProfileModifierContent<Self>
    }

    public struct DynamicProfileModifierContent<Modifier>: LanguageModelSession.DynamicProfile
    where Modifier: LanguageModelSession.DynamicProfileModifier {
        public typealias Body = Never
        fileprivate let held: any LanguageModelSession.DynamicProfile

        public var body: Never {
            fatalError("The content of a modifier has no body of its own.")
        }
    }

    public struct ModifiedDynamicProfile<Content, Modifier>: LanguageModelSession.DynamicProfile
    where Content: LanguageModelSession.DynamicProfile, Modifier: LanguageModelSession.DynamicProfileModifier {
        public typealias Body = Never
        fileprivate let content: Content
        fileprivate let change: Modifier

        public var body: Never {
            fatalError("A modified profile has no body of its own.")
        }
    }
}

extension LanguageModelSession.AnyDynamicProfile {
    @_alwaysEmitIntoClient
    public init(erasing dynamicProfile: some LanguageModelSession.DynamicProfile) {
        self.init(dynamicProfile)
    }
}

extension Never: LanguageModelSession.DynamicProfile {}

/// Everything a profile's modifiers say about a turn.
struct ProfileSettings {
    var model: (any LanguageModel)?
    var temperature: Double?
    var samplingMode: GenerationOptions.SamplingMode?
    var maximumResponseTokens: Int?
    var reasoningLevel: ContextOptions.ReasoningLevel?
    var toolCallingMode: GenerationOptions.ToolCallingMode?
    var historyTransform: (([Transcript.Entry]) -> [Transcript.Entry])?
    var errorPolicy: TranscriptErrorHandlingPolicy?
    var promptActions: [(Transcript.Prompt) async throws -> Void] = []
    var responseActions: [(Transcript.Response) async throws -> Void] = []
    var reasoningActions: [(Transcript.Reasoning) async throws -> Void] = []
    var dataActions: [(Transcript.DataEntry) async throws -> Void] = []
    var callActions: [(Transcript.ToolCall) async throws -> Void] = []
    var outputActions: [(Transcript.ToolCall, Transcript.ToolOutput) async throws -> Void] = []

    nonisolated(nonsending) func prompted(_ entry: Transcript.Prompt) async {
        for action in promptActions { try? await action(entry) }
    }

    nonisolated(nonsending) func answered(_ entry: Transcript.Response) async {
        for action in responseActions { try? await action(entry) }
    }

    nonisolated(nonsending) func reasoned(_ entry: Transcript.Reasoning) async {
        for action in reasoningActions { try? await action(entry) }
    }

    nonisolated(nonsending) func gotData(_ entry: Transcript.DataEntry) async {
        for action in dataActions { try? await action(entry) }
    }

    nonisolated(nonsending) func called(_ call: Transcript.ToolCall) async {
        for action in callActions { try? await action(call) }
    }

    nonisolated(nonsending) func gave(_ call: Transcript.ToolCall, _ output: Transcript.ToolOutput) async {
        for action in outputActions { try? await action(call, output) }
    }
}

private struct WalkState {
    var settings = ProfileSettings()
    var collected = CollectedInstructions()
}

/// The kinds of profile that hold something themselves instead of having a body.
private protocol ProfileLeaf {
    func walk(into state: inout WalkState)
}

private func walk(_ profile: any LanguageModelSession.DynamicProfile, into state: inout WalkState) {
    if let leaf = profile as? any ProfileLeaf {
        leaf.walk(into: &state)
        return
    }
    func body<Value: LanguageModelSession.DynamicProfile>(_ value: Value) {
        if Value.Body.self != Never.self {
            walk(value.body, into: &state)
        }
    }
    body(profile)
}

extension LanguageModelSession.Profile: ProfileLeaf {
    fileprivate func walk(into state: inout WalkState) {
        collect(instructions, into: &state.collected)
    }
}

extension LanguageModelSession.AnyDynamicProfile: ProfileLeaf {
    fileprivate func walk(into state: inout WalkState) {
        FoundationModels.walk(held, into: &state)
    }
}

extension LanguageModelSession.ConditionalDynamicProfile: ProfileLeaf {
    fileprivate func walk(into state: inout WalkState) {
        switch branch {
        case .trueContent(let content): FoundationModels.walk(content, into: &state)
        case .falseContent(let content): FoundationModels.walk(content, into: &state)
        }
    }
}

extension LanguageModelSession.DynamicProfileModifierContent: ProfileLeaf {
    fileprivate func walk(into state: inout WalkState) {
        FoundationModels.walk(held, into: &state)
    }
}

extension LanguageModelSession.ModifiedDynamicProfile: ProfileLeaf {
    fileprivate func walk(into state: inout WalkState) {
        let placeholder = LanguageModelSession.DynamicProfileModifierContent<Modifier>(held: content)
        FoundationModels.walk(change.body(content: placeholder), into: &state)
    }
}

/// One setting laid over a profile. Settings nearer to the content win.
private struct SettingProfile<Content: LanguageModelSession.DynamicProfile>: LanguageModelSession.DynamicProfile,
    ProfileLeaf {
    let content: Content
    let change: (inout ProfileSettings) -> Void

    var body: Never {
        fatalError("A setting has no body of its own.")
    }

    func walk(into state: inout WalkState) {
        change(&state.settings)
        FoundationModels.walk(content, into: &state)
    }
}

extension LanguageModelSession.DynamicProfile {
    public typealias Profile = LanguageModelSession.Profile
    public typealias DynamicProfile = LanguageModelSession.DynamicProfile
    public typealias SessionProperty = LanguageModelSession.SessionProperty
    public typealias SessionState = LanguageModelSession.SessionState
    public typealias SessionBinding = LanguageModelSession.SessionBinding

    public func modifier<Modifier>(_ modifier: Modifier) -> some LanguageModelSession.DynamicProfile
    where Modifier: LanguageModelSession.DynamicProfileModifier {
        LanguageModelSession.ModifiedDynamicProfile(content: self, change: modifier)
    }

    private func setting(_ change: @escaping (inout ProfileSettings) -> Void) -> SettingProfile<Self> {
        SettingProfile(content: self, change: change)
    }

    public func model(_ model: any LanguageModel) -> some LanguageModelSession.DynamicProfile {
        setting { $0.model = model }
    }

    public func model(_ model: some LanguageModel) -> some LanguageModelSession.DynamicProfile {
        setting { $0.model = model }
    }

    public func temperature(_ temperature: Double?) -> some LanguageModelSession.DynamicProfile {
        setting { $0.temperature = temperature }
    }

    public func samplingMode(
        _ samplingMode: GenerationOptions.SamplingMode?
    ) -> some LanguageModelSession.DynamicProfile {
        setting { $0.samplingMode = samplingMode }
    }

    public func maximumResponseTokens(_ maximumResponseTokens: Int?) -> some LanguageModelSession.DynamicProfile {
        setting { $0.maximumResponseTokens = maximumResponseTokens }
    }

    public func reasoningLevel(
        _ reasoningLevel: ContextOptions.ReasoningLevel?
    ) -> some LanguageModelSession.DynamicProfile {
        setting { $0.reasoningLevel = reasoningLevel }
    }

    public func toolCallingMode(
        _ toolCallingMode: GenerationOptions.ToolCallingMode?
    ) -> some LanguageModelSession.DynamicProfile {
        setting { $0.toolCallingMode = toolCallingMode }
    }

    public func historyTransform(
        _ transform: @escaping ([Transcript.Entry]) -> [Transcript.Entry]
    ) -> some LanguageModelSession.DynamicProfile {
        setting { $0.historyTransform = transform }
    }

    public func transcriptErrorHandlingPolicy(
        _ transcriptErrorHandlingPolicy: TranscriptErrorHandlingPolicy?
    ) -> some LanguageModelSession.DynamicProfile {
        setting { $0.errorPolicy = transcriptErrorHandlingPolicy }
    }

    @_alwaysEmitIntoClient
    public func onPrompt(
        @_inheritActorContext perform action: nonisolated(nonsending) sending @escaping () async throws -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        onPrompt { _ in
            try await action()
        }
    }

    public func onPrompt(
        @_inheritActorContext perform action: nonisolated(nonsending) sending @escaping (Transcript.Prompt)
            async throws -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        let held = UnsafeBox(action)
        return setting { $0.promptActions.append({ try await held.value($0) }) }
    }

    @_alwaysEmitIntoClient
    public func onResponse(
        @_inheritActorContext perform action: nonisolated(nonsending) sending @escaping () async throws -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        onResponse { _ in
            try await action()
        }
    }

    public func onResponse(
        @_inheritActorContext perform action: nonisolated(nonsending) sending @escaping (Transcript.Response)
            async throws -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        let held = UnsafeBox(action)
        return setting { $0.responseActions.append({ try await held.value($0) }) }
    }

    @_alwaysEmitIntoClient
    public func onReasoning(
        @_inheritActorContext perform action: nonisolated(nonsending) sending @escaping () async throws -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        onReasoning { _ in
            try await action()
        }
    }

    public func onReasoning(
        @_inheritActorContext perform action: nonisolated(nonsending) sending @escaping (Transcript.Reasoning)
            async throws -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        let held = UnsafeBox(action)
        return setting { $0.reasoningActions.append({ try await held.value($0) }) }
    }

    @_alwaysEmitIntoClient
    public func onDataEntry(
        @_inheritActorContext perform action: nonisolated(nonsending) sending @escaping () async throws -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        onDataEntry { _ in
            try await action()
        }
    }

    public func onDataEntry(
        @_inheritActorContext perform action: nonisolated(nonsending) sending @escaping (Transcript.DataEntry)
            async throws -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        let held = UnsafeBox(action)
        return setting { $0.dataActions.append({ try await held.value($0) }) }
    }

    @_alwaysEmitIntoClient
    public func onToolCall(
        @_inheritActorContext perform action: nonisolated(nonsending) sending @escaping () async throws -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        onToolCall { _ in
            try await action()
        }
    }

    public func onToolCall(
        @_inheritActorContext perform action: nonisolated(nonsending) sending @escaping (Transcript.ToolCall)
            async throws -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        let held = UnsafeBox(action)
        return setting { $0.callActions.append({ try await held.value($0) }) }
    }

    @_alwaysEmitIntoClient
    public func onToolOutput(
        @_inheritActorContext perform action: nonisolated(nonsending) sending @escaping () async throws -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        onToolOutput { _, _ in
            try await action()
        }
    }

    public func onToolOutput(
        @_inheritActorContext perform action: nonisolated(nonsending) sending @escaping (
            Transcript.ToolCall, Transcript.ToolOutput
        ) async throws -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        let held = UnsafeBox(action)
        return setting { $0.outputActions.append({ try await held.value($0, $1) }) }
    }

    public func onActivate(
        @_inheritActorContext perform action: sending @escaping @isolated(any) () async -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        let held = UnsafeBox(action)
        return LifecycleProfile(content: self, appeared: true, action: { await held.value() })
    }

    public func onDeactivate(
        @_inheritActorContext perform action: sending @escaping @isolated(any) () async -> Void
    ) -> some LanguageModelSession.DynamicProfile {
        let held = UnsafeBox(action)
        return LifecycleProfile(content: self, appeared: false, action: { await held.value() })
    }
}

private struct LifecycleProfile<Content: LanguageModelSession.DynamicProfile>: LanguageModelSession.DynamicProfile,
    ProfileLeaf {
    let content: Content
    let appeared: Bool
    let action: @Sendable () async -> Void

    var body: Never {
        fatalError("A lifecycle call has no body.")
    }

    func walk(into state: inout WalkState) {
        let name = "\(Content.self) \(appeared) \(state.collected.lifecycles.count)"
        state.collected.lifecycles.append(Lifecycle(name: name, appeared: appeared, action: action))
        FoundationModels.walk(content, into: &state)
    }
}

extension LanguageModelSession.DynamicProfileModifier {
    public typealias DynamicProfile = LanguageModelSession.DynamicProfile
    public typealias SessionProperty = LanguageModelSession.SessionProperty
    public typealias SessionState = LanguageModelSession.SessionState
    public typealias SessionBinding = LanguageModelSession.SessionBinding
}

func turnOf(instructions: any DynamicInstructions) -> SessionTurn {
    var collected = CollectedInstructions()
    collect(instructions, into: &collected)
    return SessionTurn(
        instructions: collected.instructions, tools: collected.tools, lifecycles: collected.lifecycles)
}

func turnOf(profile: any LanguageModelSession.DynamicProfile) -> SessionTurn {
    var state = WalkState()
    walk(profile, into: &state)
    var turn = SessionTurn(
        instructions: state.collected.instructions, tools: state.collected.tools, model: state.settings.model,
        profile: state.settings)
    turn.lifecycles = state.collected.lifecycles
    let settings = state.settings
    if settings.temperature != nil || settings.samplingMode != nil || settings.maximumResponseTokens != nil
        || settings.toolCallingMode != nil {
        turn.options = GenerationOptions(
            samplingMode: settings.samplingMode, temperature: settings.temperature,
            maximumResponseTokens: settings.maximumResponseTokens, toolCallingMode: settings.toolCallingMode)
    }
    return turn
}
