// Groups of tips of which one shows at a time.
//
// Used by apps that teach several things one after another.
// Uses the tip datastore and Observation.
//
// Main parts, in order: the group and its priorities, the current tip, then the builder.

import Foundation
import Observation

final public class TipGroup: Sendable {
    public enum Priority: Sendable {
        case firstAvailable
        case ordered
    }

    private let priority: Priority
    private let tips: [any Tip]
    private let registrar = ObservationRegistrar()

    public init(_ priority: Priority = .firstAvailable, @Tips.GroupBuilder _ builder: () -> [any Tip]) {
        self.priority = priority
        tips = builder()
        _ = TipStore.shared.watch { [weak self] in
            guard let self else { return }
            self.registrar.withMutation(of: self, keyPath: \.revision) {}
        }
    }

    @MainActor final public var currentTip: (any Tip)? {
        registrar.access(self, keyPath: \.revision)
        return current()
    }

    /// Stands for the current tip towards observers.
    private var revision: Int {
        0
    }

    private func current() -> (any Tip)? {
        for tip in tips {
            switch TipStore.shared.status(of: tip) {
            case .available: return tip
            case .invalidated: continue
            case .pending:
                if priority == .ordered { return nil }
            }
        }
        return nil
    }

    final public var currentTipUpdates: some AsyncSequence<any Tip, Never> {
        AsyncStream<any Tip> { continuation in
            let last = UnsafeHolder(LastName())
            let tell: @Sendable () -> Void = { [weak self] in
                guard let self, let tip = self.current() else { return }
                if last.value.name != tip.id {
                    last.value.name = tip.id
                    continuation.yield(tip)
                }
            }
            let key = TipStore.shared.watch(tell)
            continuation.onTermination = { _ in TipStore.shared.unwatch(key) }
            DispatchQueue.main.async(execute: tell)
        }
    }
}

private final class LastName {
    var name: String?
}

extension TipGroup: nonisolated Observable {}
extension TipGroup.Priority: Equatable {}
extension TipGroup.Priority: Hashable {}

extension Tips {
    @resultBuilder
    public struct GroupBuilder {
        public static func buildBlock() -> [any Tip] {
            []
        }

        public static func buildBlock(_ components: any Tip...) -> [any Tip] {
            components
        }

        public static func buildPartialBlock(first: any Tip) -> [any Tip] {
            [first]
        }

        public static func buildPartialBlock(first: [any Tip]) -> [any Tip] {
            first
        }

        public static func buildPartialBlock(accumulated: [any Tip], next: any Tip) -> [any Tip] {
            accumulated + [next]
        }

        public static func buildPartialBlock(accumulated: [any Tip], next: [any Tip]) -> [any Tip] {
            accumulated + next
        }

        public static func buildPartialBlock(first: Void) -> [any Tip] {
            []
        }

        public static func buildPartialBlock(first: Never) -> [any Tip] {
            fatalError()
        }

        public static func buildIf(_ element: [any Tip]?) -> [any Tip] {
            element ?? []
        }

        public static func buildEither(first: [any Tip]) -> [any Tip] {
            first
        }

        public static func buildEither(second: [any Tip]) -> [any Tip] {
            second
        }

        public static func buildArray(_ components: [[any Tip]]) -> [any Tip] {
            components.flatMap { $0 }
        }
    }
}

extension Tips.GroupBuilder: Sendable {}
