// The ways to make an `@Query` whose sections are named by an optional text (iOS 27).
//
// Used by programs' views, mostly through the code `@Query` stands for.
// Uses the wrapper in query.swift and Foundation's sort descriptors.
//
// Main parts, in order: what puts the models into sections, then the initializers.

import Foundation
import SwiftData
import SwiftUI

extension Query where Result == SectionedResults<Element, String> {
    @MainActor
    fileprivate init(
        _ descriptor: FetchDescriptor<Element>, grouped transaction: Transaction?,
        sectionBy path: KeyPath<Element, String?>
    ) {
        let group = { (models: [Element], context: ModelContext) -> SectionedResults<Element, String> in
            _computeSections(models, in: context) { (model: Element) -> String? in model[keyPath: path] ?? "" }
        }
        self.init(descriptor, transaction: transaction, grouping: group, shape: group)
    }
}

extension Query {
    @preconcurrency @MainActor
    public init<Value>(
        filter: Predicate<Element>? = nil, sort keyPath: KeyPath<Element, Value>, order: SortOrder = .forward,
        animation: Animation, sectionBy sectionKeyPath: KeyPath<Element, String?>
    )
    where Result == SectionedResults<Element, String>, Value: Comparable {
        let sorting = SortDescriptor(
            unsafeBitCast(keyPath, to: (KeyPath<Element, Value> & Sendable).self), order: order)
        let found = FetchDescriptor(predicate: filter, sortBy: [sorting])
        self.init(found, grouped: Transaction(animation: animation), sectionBy: sectionKeyPath)
    }

    @preconcurrency @MainActor
    public init<Value>(
        filter: Predicate<Element>? = nil, sort keyPath: KeyPath<Element, Value?>, order: SortOrder = .forward,
        animation: Animation, sectionBy sectionKeyPath: KeyPath<Element, String?>
    )
    where Result == SectionedResults<Element, String>, Value: Comparable {
        let sorting = SortDescriptor(
            unsafeBitCast(keyPath, to: (KeyPath<Element, Value?> & Sendable).self), order: order)
        let found = FetchDescriptor(predicate: filter, sortBy: [sorting])
        self.init(found, grouped: Transaction(animation: animation), sectionBy: sectionKeyPath)
    }

    @preconcurrency @MainActor
    public init(
        filter: Predicate<Element>? = nil, sort descriptors: [SortDescriptor<Element>] = [], animation: Animation,
        sectionBy sectionKeyPath: KeyPath<Element, String?>
    )
    where Result == SectionedResults<Element, String> {
        let found = FetchDescriptor(predicate: filter, sortBy: descriptors)
        self.init(found, grouped: Transaction(animation: animation), sectionBy: sectionKeyPath)
    }

    @preconcurrency @MainActor
    public init<Value>(
        filter: Predicate<Element>? = nil, sort keyPath: KeyPath<Element, Value>, order: SortOrder = .forward,
        transaction: Transaction? = nil, sectionBy sectionKeyPath: KeyPath<Element, String?>
    )
    where Result == SectionedResults<Element, String>, Value: Comparable {
        let sorting = SortDescriptor(
            unsafeBitCast(keyPath, to: (KeyPath<Element, Value> & Sendable).self), order: order)
        let found = FetchDescriptor(predicate: filter, sortBy: [sorting])
        self.init(found, grouped: transaction, sectionBy: sectionKeyPath)
    }

    @preconcurrency @MainActor
    public init<Value>(
        filter: Predicate<Element>? = nil, sort keyPath: KeyPath<Element, Value?>, order: SortOrder = .forward,
        transaction: Transaction? = nil, sectionBy sectionKeyPath: KeyPath<Element, String?>
    )
    where Result == SectionedResults<Element, String>, Value: Comparable {
        let sorting = SortDescriptor(
            unsafeBitCast(keyPath, to: (KeyPath<Element, Value?> & Sendable).self), order: order)
        let found = FetchDescriptor(predicate: filter, sortBy: [sorting])
        self.init(found, grouped: transaction, sectionBy: sectionKeyPath)
    }

    @preconcurrency @MainActor
    public init(
        filter: Predicate<Element>? = nil, sort descriptors: [SortDescriptor<Element>] = [], transaction:
        Transaction? = nil, sectionBy sectionKeyPath: KeyPath<Element, String?>
    )
    where Result == SectionedResults<Element, String> {
        let found = FetchDescriptor(predicate: filter, sortBy: descriptors)
        self.init(found, grouped: transaction, sectionBy: sectionKeyPath)
    }

    @preconcurrency @MainActor
    public init(
        _ descriptor: FetchDescriptor<Element>, transaction: Transaction? = nil, sectionBy sectionKeyPath:
        KeyPath<Element, String?>
    )
    where Result == SectionedResults<Element, String> {
        self.init(descriptor, grouped: transaction, sectionBy: sectionKeyPath)
    }

    @preconcurrency @MainActor
    public init(
        _ descriptor: FetchDescriptor<Element>, animation: Animation, sectionBy sectionKeyPath:
        KeyPath<Element, String?>
    )
    where Result == SectionedResults<Element, String> {
        self.init(descriptor, grouped: Transaction(animation: animation), sectionBy: sectionKeyPath)
    }
}
