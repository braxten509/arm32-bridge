// The builder behind `resolvers:`, which gathers an app's own ways of turning one kind of value into another.
//
// Used by the parameter initialisers and the query comparators.
// Uses the resolver protocols in `intent_values.swift`. Made by `differences/programs/make_builder_blocks.py`.
//
// Main parts, in order: the list built, the blocks of the new compiler, and the blocks of older ones.

import Foundation

extension ResolverSpecificationBuilder {
    public struct Specification<Output, each R>: ResolverSpecification
    where Output: _IntentValue, repeat each R: Resolver {
        public typealias Element = any Resolver
        public typealias Iterator = Array<any Resolver>.Iterator

        let list: [any Resolver]

        public func makeIterator() -> Array<any Resolver>.Iterator { list.makeIterator() }

        public static func == (a: Self, b: Self) -> Bool {
            a.list.map { AnyHashable($0) } == b.list.map { AnyHashable($0) }
        }

        public func hash(into hasher: inout Hasher) {
            for resolver in list { hasher.combine(AnyHashable(resolver)) }
        }
    }

    public static func buildExpression<ResolverType: Resolver>(_ expression: ResolverType) -> ResolverType {
        expression
    }

    public static func buildBlock() -> some ResolverSpecification { EmptyResolverSpecification<Property>() }

    public static func buildPartialBlock<R: Resolver>(
        first: R
    ) -> ResolverSpecificationBuilder<Property>.Specification<Property, R> {
        Specification<Property, R>(list: [first])
    }

    public static func buildPartialBlock<each Accumulated: Resolver, R: Resolver>(
        accumulated: ResolverSpecificationBuilder<Property>.Specification<Property, repeat each Accumulated>,
        next: R
    ) -> ResolverSpecificationBuilder<Property>.Specification<Property, repeat each Accumulated, R> {
        Specification<Property, repeat each Accumulated, R>(list: accumulated.list + [next])
    }

    public static func buildBlock<R0: Resolver>(
        _ r0: R0
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver>(
        _ r0: R0, _ r1: R1
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver, R3: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2, _ r3: R3
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2, r3])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver, R3: Resolver, R4: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2, _ r3: R3, _ r4: R4
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2, r3, r4])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver, R3: Resolver, R4: Resolver,
        R5: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2, _ r3: R3, _ r4: R4, _ r5: R5
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2, r3, r4, r5])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver, R3: Resolver, R4: Resolver,
        R5: Resolver, R6: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2, _ r3: R3, _ r4: R4, _ r5: R5, _ r6: R6
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2, r3, r4, r5, r6])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver, R3: Resolver, R4: Resolver,
        R5: Resolver, R6: Resolver, R7: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2, _ r3: R3, _ r4: R4, _ r5: R5, _ r6: R6, _ r7: R7
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2, r3, r4, r5, r6, r7])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver, R3: Resolver, R4: Resolver,
        R5: Resolver, R6: Resolver, R7: Resolver, R8: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2, _ r3: R3, _ r4: R4, _ r5: R5, _ r6: R6, _ r7: R7, _ r8: R8
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2, r3, r4, r5, r6, r7, r8])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver, R3: Resolver, R4: Resolver,
        R5: Resolver, R6: Resolver, R7: Resolver, R8: Resolver, R9: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2, _ r3: R3, _ r4: R4, _ r5: R5, _ r6: R6, _ r7: R7, _ r8: R8, _ r9: R9
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2, r3, r4, r5, r6, r7, r8, r9])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver, R3: Resolver, R4: Resolver,
        R5: Resolver, R6: Resolver, R7: Resolver, R8: Resolver, R9: Resolver, R10: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2, _ r3: R3, _ r4: R4, _ r5: R5, _ r6: R6, _ r7: R7, _ r8: R8, _ r9: R9,
        _ r10: R10
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2, r3, r4, r5, r6, r7, r8, r9, r10])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver, R3: Resolver, R4: Resolver,
        R5: Resolver, R6: Resolver, R7: Resolver, R8: Resolver, R9: Resolver, R10: Resolver, R11: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2, _ r3: R3, _ r4: R4, _ r5: R5, _ r6: R6, _ r7: R7, _ r8: R8, _ r9: R9,
        _ r10: R10, _ r11: R11
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2, r3, r4, r5, r6, r7, r8, r9, r10, r11])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver, R3: Resolver, R4: Resolver,
        R5: Resolver, R6: Resolver, R7: Resolver, R8: Resolver, R9: Resolver, R10: Resolver, R11: Resolver,
        R12: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2, _ r3: R3, _ r4: R4, _ r5: R5, _ r6: R6, _ r7: R7, _ r8: R8, _ r9: R9,
        _ r10: R10, _ r11: R11, _ r12: R12
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2, r3, r4, r5, r6, r7, r8, r9, r10, r11, r12])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver, R3: Resolver, R4: Resolver,
        R5: Resolver, R6: Resolver, R7: Resolver, R8: Resolver, R9: Resolver, R10: Resolver, R11: Resolver,
        R12: Resolver, R13: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2, _ r3: R3, _ r4: R4, _ r5: R5, _ r6: R6, _ r7: R7, _ r8: R8, _ r9: R9,
        _ r10: R10, _ r11: R11, _ r12: R12, _ r13: R13
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2, r3, r4, r5, r6, r7, r8, r9, r10, r11, r12, r13])
    }

    public static func buildBlock<R0: Resolver, R1: Resolver, R2: Resolver, R3: Resolver, R4: Resolver,
        R5: Resolver, R6: Resolver, R7: Resolver, R8: Resolver, R9: Resolver, R10: Resolver, R11: Resolver,
        R12: Resolver, R13: Resolver, R14: Resolver>(
        _ r0: R0, _ r1: R1, _ r2: R2, _ r3: R3, _ r4: R4, _ r5: R5, _ r6: R6, _ r7: R7, _ r8: R8, _ r9: R9,
        _ r10: R10, _ r11: R11, _ r12: R12, _ r13: R13, _ r14: R14
    ) -> some ResolverSpecification {
        Specification<Property>(list: [ r0, r1, r2, r3, r4, r5, r6, r7, r8, r9, r10, r11, r12, r13, r14])
    }
}
