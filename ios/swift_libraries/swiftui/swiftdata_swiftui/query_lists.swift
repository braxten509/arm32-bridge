// The ways to say what an `@Query` of a plain list shows.
//
// Used by programs' views, mostly through the code `@Query` stands for.
// Uses the wrapper in query.swift and Foundation's sort descriptors.
//
// Main parts, in order: filters with key paths or sort descriptors, then whole search descriptors.

import Foundation
import SwiftData
import SwiftUI

extension Query {
    @preconcurrency @MainActor
    public init<Value>(
        filter: Predicate<Element>? = nil, sort keyPath: KeyPath<Element, Value>, order: SortOrder = .forward,
        animation: Animation
    )
    where Result == [Element], Value: Comparable {
        let sorting = SortDescriptor(
            unsafeBitCast(keyPath, to: (KeyPath<Element, Value> & Sendable).self), order: order)
        let found = FetchDescriptor(predicate: filter, sortBy: [sorting])
        self.init(found, transaction: Transaction(animation: animation)) { models, _ in models }
    }

    @preconcurrency @MainActor
    public init<Value>(
        filter: Predicate<Element>? = nil, sort keyPath: KeyPath<Element, Value?>, order: SortOrder = .forward,
        animation: Animation
    )
    where Result == [Element], Value: Comparable {
        let sorting = SortDescriptor(
            unsafeBitCast(keyPath, to: (KeyPath<Element, Value?> & Sendable).self), order: order)
        let found = FetchDescriptor(predicate: filter, sortBy: [sorting])
        self.init(found, transaction: Transaction(animation: animation)) { models, _ in models }
    }

    @preconcurrency @MainActor
    public init(
        filter: Predicate<Element>? = nil, sort descriptors: [SortDescriptor<Element>] = [], animation: Animation
    )
    where Result == [Element] {
        let found = FetchDescriptor(predicate: filter, sortBy: descriptors)
        self.init(found, transaction: Transaction(animation: animation)) { models, _ in models }
    }

    @preconcurrency @MainActor
    public init<Value>(
        filter: Predicate<Element>? = nil, sort keyPath: KeyPath<Element, Value>, order: SortOrder = .forward,
        transaction: Transaction? = nil
    )
    where Result == [Element], Value: Comparable {
        let sorting = SortDescriptor(
            unsafeBitCast(keyPath, to: (KeyPath<Element, Value> & Sendable).self), order: order)
        let found = FetchDescriptor(predicate: filter, sortBy: [sorting])
        self.init(found, transaction: transaction) { models, _ in models }
    }

    @preconcurrency @MainActor
    public init<Value>(
        filter: Predicate<Element>? = nil, sort keyPath: KeyPath<Element, Value?>, order: SortOrder = .forward,
        transaction: Transaction? = nil
    )
    where Result == [Element], Value: Comparable {
        let sorting = SortDescriptor(
            unsafeBitCast(keyPath, to: (KeyPath<Element, Value?> & Sendable).self), order: order)
        let found = FetchDescriptor(predicate: filter, sortBy: [sorting])
        self.init(found, transaction: transaction) { models, _ in models }
    }

    @preconcurrency @MainActor
    public init(
        filter: Predicate<Element>? = nil, sort descriptors: [SortDescriptor<Element>] = [], transaction:
        Transaction? = nil
    )
    where Result == [Element] {
        let found = FetchDescriptor(predicate: filter, sortBy: descriptors)
        self.init(found, transaction: transaction) { models, _ in models }
    }

    @preconcurrency @MainActor
    public init(_ descriptor: FetchDescriptor<Element>, transaction: Transaction? = nil)
    where Result == [Element] {
        self.init(descriptor, transaction: transaction) { models, _ in models }
    }

    @preconcurrency @MainActor
    public init(_ descriptor: FetchDescriptor<Element>, animation: Animation)
    where Result == [Element] {
        self.init(descriptor, transaction: Transaction(animation: animation)) { models, _ in models }
    }
}
