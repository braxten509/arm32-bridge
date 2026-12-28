// The lists of choices a shortcut's parameter offers, gathered by their own builder.
//
// Used by `AppShortcutParameterPresentation`. Made by `differences/programs/make_builder_blocks.py`.
// Uses the options providers in `app_entities.swift`. Only Siri and Shortcuts would show the lists.
//
// Main parts, in order: a list and the specification, then the builder's blocks.

import Foundation

public protocol AppShortcutOptionsCollectionProtocol {
    associatedtype Provider: DynamicOptionsProvider

    var dynamicOptionsProvider: Provider { get }
    var title: LocalizedStringResource { get }
    var systemImageName: String? { get }
}

public struct AppShortcutOptionsCollection<Provider>: AppShortcutOptionsCollectionProtocol
where Provider: DynamicOptionsProvider {
    public let dynamicOptionsProvider: Provider
    public let title: LocalizedStringResource
    public let systemImageName: String?

    public init(_ dynamicOptionsProvider: Provider, title: LocalizedStringResource, systemImageName: String? = nil) {
        self.dynamicOptionsProvider = dynamicOptionsProvider
        self.title = title
        self.systemImageName = systemImageName
    }
}

public protocol AppShortcutOptionsCollectionSpecification<Value>: Sendable, Sequence
where Element == any AppShortcutOptionsCollectionProtocol {
    associatedtype Value: _IntentValue
}

struct ShortcutOptionsList<Value: _IntentValue>: AppShortcutOptionsCollectionSpecification, @unchecked Sendable {
    let list: [any AppShortcutOptionsCollectionProtocol]

    func makeIterator() -> IndexingIterator<[any AppShortcutOptionsCollectionProtocol]> { list.makeIterator() }
}

@resultBuilder
public enum AppShortcutOptionsCollectionSpecificationBuilder<Value> where Value: _IntentValue {}

extension AppShortcutOptionsCollectionSpecificationBuilder {
    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol,
        C3: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2, _ c3: C3
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2, c3])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol,
        C3: AppShortcutOptionsCollectionProtocol, C4: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2, _ c3: C3, _ c4: C4
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2, c3, c4])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol,
        C3: AppShortcutOptionsCollectionProtocol, C4: AppShortcutOptionsCollectionProtocol,
        C5: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2, _ c3: C3, _ c4: C4, _ c5: C5
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2, c3, c4, c5])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol,
        C3: AppShortcutOptionsCollectionProtocol, C4: AppShortcutOptionsCollectionProtocol,
        C5: AppShortcutOptionsCollectionProtocol, C6: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2, _ c3: C3, _ c4: C4, _ c5: C5, _ c6: C6
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2, c3, c4, c5, c6])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol,
        C3: AppShortcutOptionsCollectionProtocol, C4: AppShortcutOptionsCollectionProtocol,
        C5: AppShortcutOptionsCollectionProtocol, C6: AppShortcutOptionsCollectionProtocol,
        C7: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2, _ c3: C3, _ c4: C4, _ c5: C5, _ c6: C6, _ c7: C7
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2, c3, c4, c5, c6, c7])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol,
        C3: AppShortcutOptionsCollectionProtocol, C4: AppShortcutOptionsCollectionProtocol,
        C5: AppShortcutOptionsCollectionProtocol, C6: AppShortcutOptionsCollectionProtocol,
        C7: AppShortcutOptionsCollectionProtocol, C8: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2, _ c3: C3, _ c4: C4, _ c5: C5, _ c6: C6, _ c7: C7, _ c8: C8
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2, c3, c4, c5, c6, c7, c8])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol,
        C3: AppShortcutOptionsCollectionProtocol, C4: AppShortcutOptionsCollectionProtocol,
        C5: AppShortcutOptionsCollectionProtocol, C6: AppShortcutOptionsCollectionProtocol,
        C7: AppShortcutOptionsCollectionProtocol, C8: AppShortcutOptionsCollectionProtocol,
        C9: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2, _ c3: C3, _ c4: C4, _ c5: C5, _ c6: C6, _ c7: C7, _ c8: C8, _ c9: C9
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2, c3, c4, c5, c6, c7, c8, c9])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol,
        C3: AppShortcutOptionsCollectionProtocol, C4: AppShortcutOptionsCollectionProtocol,
        C5: AppShortcutOptionsCollectionProtocol, C6: AppShortcutOptionsCollectionProtocol,
        C7: AppShortcutOptionsCollectionProtocol, C8: AppShortcutOptionsCollectionProtocol,
        C9: AppShortcutOptionsCollectionProtocol, C10: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2, _ c3: C3, _ c4: C4, _ c5: C5, _ c6: C6, _ c7: C7, _ c8: C8, _ c9: C9,
        _ c10: C10
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2, c3, c4, c5, c6, c7, c8, c9, c10])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol,
        C3: AppShortcutOptionsCollectionProtocol, C4: AppShortcutOptionsCollectionProtocol,
        C5: AppShortcutOptionsCollectionProtocol, C6: AppShortcutOptionsCollectionProtocol,
        C7: AppShortcutOptionsCollectionProtocol, C8: AppShortcutOptionsCollectionProtocol,
        C9: AppShortcutOptionsCollectionProtocol, C10: AppShortcutOptionsCollectionProtocol,
        C11: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2, _ c3: C3, _ c4: C4, _ c5: C5, _ c6: C6, _ c7: C7, _ c8: C8, _ c9: C9,
        _ c10: C10, _ c11: C11
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2, c3, c4, c5, c6, c7, c8, c9, c10, c11])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol,
        C3: AppShortcutOptionsCollectionProtocol, C4: AppShortcutOptionsCollectionProtocol,
        C5: AppShortcutOptionsCollectionProtocol, C6: AppShortcutOptionsCollectionProtocol,
        C7: AppShortcutOptionsCollectionProtocol, C8: AppShortcutOptionsCollectionProtocol,
        C9: AppShortcutOptionsCollectionProtocol, C10: AppShortcutOptionsCollectionProtocol,
        C11: AppShortcutOptionsCollectionProtocol, C12: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2, _ c3: C3, _ c4: C4, _ c5: C5, _ c6: C6, _ c7: C7, _ c8: C8, _ c9: C9,
        _ c10: C10, _ c11: C11, _ c12: C12
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2, c3, c4, c5, c6, c7, c8, c9, c10, c11, c12])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol,
        C3: AppShortcutOptionsCollectionProtocol, C4: AppShortcutOptionsCollectionProtocol,
        C5: AppShortcutOptionsCollectionProtocol, C6: AppShortcutOptionsCollectionProtocol,
        C7: AppShortcutOptionsCollectionProtocol, C8: AppShortcutOptionsCollectionProtocol,
        C9: AppShortcutOptionsCollectionProtocol, C10: AppShortcutOptionsCollectionProtocol,
        C11: AppShortcutOptionsCollectionProtocol, C12: AppShortcutOptionsCollectionProtocol,
        C13: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2, _ c3: C3, _ c4: C4, _ c5: C5, _ c6: C6, _ c7: C7, _ c8: C8, _ c9: C9,
        _ c10: C10, _ c11: C11, _ c12: C12, _ c13: C13
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2, c3, c4, c5, c6, c7, c8, c9, c10, c11, c12, c13])
    }

    public static func buildBlock<C0: AppShortcutOptionsCollectionProtocol,
        C1: AppShortcutOptionsCollectionProtocol, C2: AppShortcutOptionsCollectionProtocol,
        C3: AppShortcutOptionsCollectionProtocol, C4: AppShortcutOptionsCollectionProtocol,
        C5: AppShortcutOptionsCollectionProtocol, C6: AppShortcutOptionsCollectionProtocol,
        C7: AppShortcutOptionsCollectionProtocol, C8: AppShortcutOptionsCollectionProtocol,
        C9: AppShortcutOptionsCollectionProtocol, C10: AppShortcutOptionsCollectionProtocol,
        C11: AppShortcutOptionsCollectionProtocol, C12: AppShortcutOptionsCollectionProtocol,
        C13: AppShortcutOptionsCollectionProtocol, C14: AppShortcutOptionsCollectionProtocol>(
        _ c0: C0, _ c1: C1, _ c2: C2, _ c3: C3, _ c4: C4, _ c5: C5, _ c6: C6, _ c7: C7, _ c8: C8, _ c9: C9,
        _ c10: C10, _ c11: C11, _ c12: C12, _ c13: C13, _ c14: C14
    ) -> some AppShortcutOptionsCollectionSpecification<Value> {
        ShortcutOptionsList<Value>(list: [ c0, c1, c2, c3, c4, c5, c6, c7, c8, c9, c10, c11, c12, c13, c14])
    }
}
