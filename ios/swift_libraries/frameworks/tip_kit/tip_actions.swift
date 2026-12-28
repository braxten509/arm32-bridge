// A tip's buttons, its display options, and the builders that list them.
//
// Used by apps' tips.
// Uses SwiftUI's texts.
//
// Main parts, in order: actions and their builder, the options, then the options' builder.

import Foundation
import SwiftUI

extension Tips {
    public struct Action: Identifiable {
        public typealias ID = String

        public let id: String
        public let index: Int?
        public let label: @Sendable () -> Text
        @preconcurrency
        public let handler: @MainActor @Sendable () -> Void

        @_silgen_name("$s6TipKit4TipsO6ActionV2id7perform_AESSSg_yyc7SwiftUI4TextVyYbctcfC")
        @preconcurrency
        public init(
            id: String? = nil, perform handler: @escaping @MainActor @Sendable () -> Void = {},
            _ label: @escaping @Sendable () -> Text
        ) {
            self.id = id ?? UUID().uuidString
            index = nil
            self.label = label
            self.handler = handler
        }

        @preconcurrency
        nonisolated public init(
            id: String? = nil, title: some StringProtocol,
            perform handler: @escaping @MainActor @Sendable () -> Void = {}
        ) {
            let words = String(title)
            self.init(id: id ?? words, perform: handler) { Text(words) }
        }

        private init(
            id: String, index: Int?, label: @escaping @Sendable () -> Text,
            handler: @escaping @MainActor @Sendable () -> Void
        ) {
            self.id = id
            self.index = index
            self.label = label
            self.handler = handler
        }

        @usableFromInline
        internal func with(index: Int) -> Tips.Action {
            Action(id: id, index: index, label: label, handler: handler)
        }
    }

    @resultBuilder
    public struct ActionBuilder {
        @inlinable public static func buildExpression(_ element: Tips.Action) -> [Tips.Action] {
            [element]
        }

        @inlinable public static func buildExpression(_ component: [Tips.Action]) -> [Tips.Action] {
            component
        }

        @inlinable public static func buildPartialBlock(first: [Tips.Action]) -> [Tips.Action] {
            first
        }

        @inlinable public static func buildPartialBlock(
            accumulated: [Tips.Action], next: [Tips.Action]
        ) -> [Tips.Action] {
            accumulated + next
        }

        @inlinable public static func buildArray(_ components: [[Tips.Action]]) -> [Tips.Action] {
            components.reduce(into: [], { $0.append(contentsOf: $1) })
        }

        @inlinable public static func buildEither(first component: [Tips.Action]) -> [Tips.Action] {
            component
        }

        @inlinable public static func buildEither(second component: [Tips.Action]) -> [Tips.Action] {
            component
        }

        @inlinable public static func buildLimitedAvailability(_ component: [Tips.Action]) -> [Tips.Action] {
            component
        }

        @inlinable public static func buildOptional(_ component: [Tips.Action]?) -> [Tips.Action] {
            component ?? []
        }

        @inlinable public static func buildFinalResult(_ component: [Tips.Action]) -> [Tips.Action] {
            component
                .enumerated()
                .map({ index, action in action.with(index: index) })
        }
    }
}

extension Tips.Action: Sendable {}
extension Tips.ActionBuilder: Sendable {}

public protocol TipOption: Sendable {}

extension Tips {
    public struct IgnoresDisplayFrequency: TipOption {
        let value: Bool

        public init(_ ignoresDisplayFrequency: Bool) {
            value = ignoresDisplayFrequency
        }
    }

    public struct MaxDisplayCount: TipOption {
        let value: Int

        public init(_ maxDisplayCount: Int) {
            value = maxDisplayCount
        }
    }

    public struct MaxDisplayDuration: TipOption {
        let value: TimeInterval

        public init(_ maxDisplayDuration: TimeInterval) {
            value = maxDisplayDuration
        }
    }
}

/// Several options as one, while the builder puts them together.
struct OptionList: TipOption {
    var options: [any TipOption]

    init(_ options: [any TipOption]) {
        self.options = options.flatMap { option in
            (option as? OptionList)?.options ?? [option]
        }
    }
}

extension Tips {
    @resultBuilder
    public struct OptionsBuilder {
        public static func buildExpression(_ child: some TipOption) -> some TipOption {
            OptionList([child])
        }

        @_disfavoredOverload
        public static func buildExpression(_ child: (any TipOption)?) -> some TipOption {
            OptionList(child.map { [$0] } ?? [])
        }

        public static func buildExpression(_ child: [some TipOption]) -> some TipOption {
            OptionList(child)
        }

        @_disfavoredOverload
        public static func buildExpression(_ child: [(any TipOption)?]) -> some TipOption {
            OptionList(child.compactMap { $0 })
        }

        public static func buildEither(first: some TipOption) -> some TipOption {
            OptionList([first])
        }

        public static func buildEither(second: some TipOption) -> some TipOption {
            OptionList([second])
        }

        public static func buildOptional(_ component: (any TipOption)?) -> some TipOption {
            OptionList(component.map { [$0] } ?? [])
        }

        public static func buildOptional(_ component: [(any TipOption)?]) -> some TipOption {
            OptionList(component.compactMap { $0 })
        }

        public static func buildBlock() -> some TipOption {
            OptionList([])
        }

        public static func buildPartialBlock(first: some TipOption) -> some TipOption {
            OptionList([first])
        }

        public static func buildPartialBlock(accumulated: some TipOption, next: some TipOption) -> some TipOption {
            OptionList([accumulated, next])
        }

        public static func buildFinalResult(_ component: some TipOption) -> [any TipOption] {
            OptionList([component]).options
        }
    }
}

extension Tips.OptionsBuilder: Sendable {}
