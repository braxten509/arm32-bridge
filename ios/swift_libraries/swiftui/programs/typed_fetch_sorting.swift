// Converts typed sort descriptors to the descriptors used by Core Data.
//
// Used by typed fetch requests and by code that changes their order.
// Uses the modern Foundation descriptor bridge.
//
// Main parts, in order: conversions, fetch configuration, and section configuration.

#if SWIFTUI_TYPED_FOUNDATION
    import CoreData
    import Foundation

    private func typedSorts<Result: NSManagedObject>(_ descriptors: [NSSortDescriptor]) -> [SortDescriptor<Result>] {
        return descriptors.compactMap { SortDescriptor($0, comparing: Result.self) }
    }

    extension FetchRequest where Result: NSManagedObject {
        @MainActor @preconcurrency
        public init(
            sortDescriptors: [SortDescriptor<Result>], predicate: NSPredicate? = nil, animation: Animation? = nil
        ) {
            self.init(
                sortDescriptors: sortDescriptors.map { NSSortDescriptor($0) }, predicate: predicate,
                animation: animation)
        }
    }

    extension FetchRequest.Configuration where Result: NSManagedObject {
        @MainActor @preconcurrency
        public var sortDescriptors: [SortDescriptor<Result>] {
            get { return typedSorts(nsSortDescriptors) }
            set { nsSortDescriptors = newValue.map { NSSortDescriptor($0) } }
        }
    }

    extension FetchedResults where Result: NSManagedObject {
        @MainActor @preconcurrency
        public var sortDescriptors: [SortDescriptor<Result>] {
            get { return typedSorts(nsSortDescriptors) }
            nonmutating set { nsSortDescriptors = newValue.map { NSSortDescriptor($0) } }
        }
    }

    extension SectionedFetchRequest where Result: NSManagedObject {
        @MainActor @preconcurrency
        public init(
            sectionIdentifier: KeyPath<Result, SectionIdentifier>, sortDescriptors: [SortDescriptor<Result>],
            predicate: NSPredicate? = nil, animation: Animation? = nil
        ) {
            self.init(
                sectionIdentifier: sectionIdentifier, sortDescriptors: sortDescriptors.map { NSSortDescriptor($0) },
                predicate: predicate, animation: animation)
        }
    }

    extension SectionedFetchRequest.Configuration where Result: NSManagedObject {
        public var sortDescriptors: [SortDescriptor<Result>] {
            get { return typedSorts(nsSortDescriptors) }
            set { nsSortDescriptors = newValue.map { NSSortDescriptor($0) } }
        }
    }

    extension SectionedFetchResults where Result: NSManagedObject {
        @MainActor @preconcurrency
        public var sortDescriptors: [SortDescriptor<Result>] {
            get { return typedSorts(nsSortDescriptors) }
            nonmutating set { nsSortDescriptors = newValue.map { NSSortDescriptor($0) } }
        }
    }
#endif
