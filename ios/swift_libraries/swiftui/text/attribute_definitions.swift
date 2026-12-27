// Applies a program's rules to the attributes of each text run.
//
// Used by rich text views and pasted text.
// Uses a builder to keep rules in the order the program wrote them.
//
// Main parts, in order: definition inputs, builder, built-in rules, and view settings.

import Foundation

public enum AttributedTextFormatting {
    public struct _Inputs<Definition> {
        let definition: Definition
    }

    public struct _Outputs<Definition> {
        let apply: (inout AttributeContainer) -> Void
    }

    @resultBuilder
    public struct DefinitionBuilder<Scope> {
        public static func buildExpression<D: AttributedTextFormattingDefinition>(_ definition: D) -> D
        where D.Scope == Scope { definition }

        public static func buildBlock<D: AttributedTextFormattingDefinition>(_ definition: D) -> D { definition }

        public static func buildBlock<S: AttributeScope>() -> EmptyDefinition<S> { EmptyDefinition() }

        public static func buildBlock<F: AttributedTextFormattingDefinition,
        each D: AttributedTextFormattingDefinition>(
            _ first: F, _ definition: repeat each D
        ) -> TupleDefinition<F.Scope, F, repeat each D> {
            TupleDefinition(definition: first, repeat each definition)
        }

        public static func buildLimitedAvailability<D: AttributedTextFormattingDefinition>(
            _ definition: D
        ) -> AnyDefinition<Scope> where D.Scope == Scope {
            AnyDefinition(definition)
        }

        public static func buildIf<D: AttributedTextFormattingDefinition>(_ definition: D?) -> D?
        where D.Scope == Scope { definition }

        public static func buildEither<T: AttributedTextFormattingDefinition, F: AttributedTextFormattingDefinition>(
            first: T
        ) -> _ConditionalContent<T, F> where T.Scope == Scope, T.Scope == F.Scope {
            _ConditionalContent(storage: .trueContent(first))
        }

        public static func buildEither<T: AttributedTextFormattingDefinition, F: AttributedTextFormattingDefinition>(
            second: F
        ) -> _ConditionalContent<T, F> where T.Scope == Scope, T.Scope == F.Scope {
            _ConditionalContent(storage: .falseContent(second))
        }
    }

    public struct EmptyDefinition<Scope: AttributeScope>: AttributedTextFormattingDefinition {
        public init() {}
        public var body: Self { self }
        public static func _makeDefinition(_ inputs: _Inputs<Self>) -> _Outputs<Self> {
            _Outputs(apply: { _ in })
        }
    }

    public struct AnyDefinition<Scope: AttributeScope>: AttributedTextFormattingDefinition {
        private let apply: (inout AttributeContainer) -> Void

        public init<D: AttributedTextFormattingDefinition>(_ definition: D) where D.Scope == Scope {
            apply = D._makeDefinition(_Inputs(definition: definition)).apply
        }

        public var body: Self { self }

        public static func _makeDefinition(_ inputs: _Inputs<Self>) -> _Outputs<Self> {
            _Outputs(apply: inputs.definition.apply)
        }
    }

    public struct TupleDefinition<Scope: AttributeScope, each Definition: AttributedTextFormattingDefinition>:
        AttributedTextFormattingDefinition
    {
        private let definition: (repeat each Definition)

        public init(definition: repeat each Definition) {
            self.definition = (repeat each definition)
        }

        public var body: Self { self }

        public static func _makeDefinition(_ inputs: _Inputs<Self>) -> _Outputs<Self> {
            func make<D: AttributedTextFormattingDefinition>(_ definition: D) -> (inout AttributeContainer) -> Void {
                D._makeDefinition(_Inputs(definition: definition)).apply
            }
            var rules: [(inout AttributeContainer) -> Void] = []
            repeat rules.append(make(each inputs.definition.definition))
            return _Outputs { container in
                for rule in rules { rule(&container) }
            }
        }
    }
}

public protocol AttributedTextFormattingDefinition<Scope> {
    associatedtype Body: AttributedTextFormattingDefinition
    associatedtype Scope: AttributeScope where Scope == Body.Scope

    @AttributedTextFormatting.DefinitionBuilder<Scope> var body: Body { get }
    static func _makeDefinition(
        _ inputs: AttributedTextFormatting._Inputs<Self>
    ) -> AttributedTextFormatting._Outputs<Self>
}

extension AttributedTextFormattingDefinition {
    public typealias ValueConstraint = AttributedTextFormatting.ValueConstraint

    public static func _makeDefinition(
        _ inputs: AttributedTextFormatting._Inputs<Self>
    ) -> AttributedTextFormatting._Outputs<Self> {
        let output = Body._makeDefinition(.init(definition: inputs.definition.body))
        return .init(apply: output.apply)
    }

    public func constrain(_ container: inout AttributeContainer) {
        Self._makeDefinition(.init(definition: self)).apply(&container)
    }

    public func constrain(_ string: inout AttributedString) {
        let apply = Self._makeDefinition(.init(definition: self)).apply
        for run in Array(string.runs) {
            var container = run.attributes
            apply(&container)
            if container != run.attributes { string[run.range].setAttributes(container) }
        }
    }
}

extension Optional: AttributedTextFormattingDefinition where Wrapped: AttributedTextFormattingDefinition {
    public typealias Scope = Wrapped.Scope

    public var body: some AttributedTextFormattingDefinition<Scope> {
        if let definition = self {
            AttributedTextFormatting.AnyDefinition<Scope>(definition)
        } else {
            AttributedTextFormatting.EmptyDefinition<Scope>()
        }
    }
}

extension _ConditionalContent: AttributedTextFormattingDefinition
where TrueContent: AttributedTextFormattingDefinition, FalseContent: AttributedTextFormattingDefinition,
    TrueContent.Scope == FalseContent.Scope
{
    public typealias Scope = TrueContent.Scope

    @usableFromInline
    internal init(storage: Storage) { self.storage = storage }

    public var body: _ConditionalContent<TrueContent, FalseContent> { self }

    public static func _makeDefinition(
        _ inputs: AttributedTextFormatting._Inputs<Self>
    ) -> AttributedTextFormatting._Outputs<Self> {
        switch inputs.definition.storage {
        case let .trueContent(value):
            return .init(apply: TrueContent._makeDefinition(.init(definition: value)).apply)
        case let .falseContent(value):
            return .init(apply: FalseContent._makeDefinition(.init(definition: value)).apply)
        }
    }
}

private struct AttributedTextDefinitionKey: EnvironmentKey {
    static let defaultValue: ((inout AttributedString) -> Void)? = nil
}

extension EnvironmentValues {
    var attributedTextDefinition: ((inout AttributedString) -> Void)? {
        get { self[AttributedTextDefinitionKey.self] }
        set { self[AttributedTextDefinitionKey.self] = newValue }
    }
}

extension View {
    nonisolated public func attributedTextFormattingDefinition<D: AttributedTextFormattingDefinition>(
        _ definition: D
    ) -> some View {
        environment(\.attributedTextDefinition, { text in definition.constrain(&text) })
    }

    nonisolated public func attributedTextFormattingDefinition<S: AttributeScope>(
        _ path: KeyPath<AttributeScopes, S.Type>
    ) -> some View {
        attributedTextFormattingDefinition(S.self)
    }

    nonisolated public func attributedTextFormattingDefinition<S: AttributeScope>(_ scope: S.Type) -> some View {
        attributedTextFormattingDefinition(AttributedTextFormatting.EmptyDefinition<S>())
    }
}
