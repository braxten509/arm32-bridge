// Loading two to eight properties at once, under the names apps built with older kits call.
//
// Used by games built before the variadic form of load. A plain overload for each count has the very
// symbol name those games ask for; it stands behind the variadic form for code compiled now.
// Uses the status reading of `async_loading.swift`.
//
// Main parts, in order: one entry point for each count of properties.

@_exported import AVFoundation
import Foundation

extension AVAsynchronousKeyValueLoading {
    @_disfavoredOverload
    public func load<A, B>(
        _ propertyA: AVAsyncProperty<Self, A>,
        _ propertyB: AVAsyncProperty<Self, B>
    ) async throws -> (A, B) {
        await loadValues(forKeys: [
            propertyA.key,
            propertyB.key,
        ])
        return try (
            value(of: propertyA),
            value(of: propertyB)
        )
    }

    @_disfavoredOverload
    public func load<A, B, C>(
        _ propertyA: AVAsyncProperty<Self, A>,
        _ propertyB: AVAsyncProperty<Self, B>,
        _ propertyC: AVAsyncProperty<Self, C>
    ) async throws -> (A, B, C) {
        await loadValues(forKeys: [
            propertyA.key,
            propertyB.key,
            propertyC.key,
        ])
        return try (
            value(of: propertyA),
            value(of: propertyB),
            value(of: propertyC)
        )
    }

    @_disfavoredOverload
    public func load<A, B, C, D>(
        _ propertyA: AVAsyncProperty<Self, A>,
        _ propertyB: AVAsyncProperty<Self, B>,
        _ propertyC: AVAsyncProperty<Self, C>,
        _ propertyD: AVAsyncProperty<Self, D>
    ) async throws -> (A, B, C, D) {
        await loadValues(forKeys: [
            propertyA.key,
            propertyB.key,
            propertyC.key,
            propertyD.key,
        ])
        return try (
            value(of: propertyA),
            value(of: propertyB),
            value(of: propertyC),
            value(of: propertyD)
        )
    }

    @_disfavoredOverload
    public func load<A, B, C, D, E>(
        _ propertyA: AVAsyncProperty<Self, A>,
        _ propertyB: AVAsyncProperty<Self, B>,
        _ propertyC: AVAsyncProperty<Self, C>,
        _ propertyD: AVAsyncProperty<Self, D>,
        _ propertyE: AVAsyncProperty<Self, E>
    ) async throws -> (A, B, C, D, E) {
        await loadValues(forKeys: [
            propertyA.key,
            propertyB.key,
            propertyC.key,
            propertyD.key,
            propertyE.key,
        ])
        return try (
            value(of: propertyA),
            value(of: propertyB),
            value(of: propertyC),
            value(of: propertyD),
            value(of: propertyE)
        )
    }

    @_disfavoredOverload
    public func load<A, B, C, D, E, F>(
        _ propertyA: AVAsyncProperty<Self, A>,
        _ propertyB: AVAsyncProperty<Self, B>,
        _ propertyC: AVAsyncProperty<Self, C>,
        _ propertyD: AVAsyncProperty<Self, D>,
        _ propertyE: AVAsyncProperty<Self, E>,
        _ propertyF: AVAsyncProperty<Self, F>
    ) async throws -> (A, B, C, D, E, F) {
        await loadValues(forKeys: [
            propertyA.key,
            propertyB.key,
            propertyC.key,
            propertyD.key,
            propertyE.key,
            propertyF.key,
        ])
        return try (
            value(of: propertyA),
            value(of: propertyB),
            value(of: propertyC),
            value(of: propertyD),
            value(of: propertyE),
            value(of: propertyF)
        )
    }

    @_disfavoredOverload
    public func load<A, B, C, D, E, F, G>(
        _ propertyA: AVAsyncProperty<Self, A>,
        _ propertyB: AVAsyncProperty<Self, B>,
        _ propertyC: AVAsyncProperty<Self, C>,
        _ propertyD: AVAsyncProperty<Self, D>,
        _ propertyE: AVAsyncProperty<Self, E>,
        _ propertyF: AVAsyncProperty<Self, F>,
        _ propertyG: AVAsyncProperty<Self, G>
    ) async throws -> (A, B, C, D, E, F, G) {
        await loadValues(forKeys: [
            propertyA.key,
            propertyB.key,
            propertyC.key,
            propertyD.key,
            propertyE.key,
            propertyF.key,
            propertyG.key,
        ])
        return try (
            value(of: propertyA),
            value(of: propertyB),
            value(of: propertyC),
            value(of: propertyD),
            value(of: propertyE),
            value(of: propertyF),
            value(of: propertyG)
        )
    }

    @_disfavoredOverload
    public func load<A, B, C, D, E, F, G, H>(
        _ propertyA: AVAsyncProperty<Self, A>,
        _ propertyB: AVAsyncProperty<Self, B>,
        _ propertyC: AVAsyncProperty<Self, C>,
        _ propertyD: AVAsyncProperty<Self, D>,
        _ propertyE: AVAsyncProperty<Self, E>,
        _ propertyF: AVAsyncProperty<Self, F>,
        _ propertyG: AVAsyncProperty<Self, G>,
        _ propertyH: AVAsyncProperty<Self, H>
    ) async throws -> (A, B, C, D, E, F, G, H) {
        await loadValues(forKeys: [
            propertyA.key,
            propertyB.key,
            propertyC.key,
            propertyD.key,
            propertyE.key,
            propertyF.key,
            propertyG.key,
            propertyH.key,
        ])
        return try (
            value(of: propertyA),
            value(of: propertyB),
            value(of: propertyC),
            value(of: propertyD),
            value(of: propertyE),
            value(of: propertyF),
            value(of: propertyG),
            value(of: propertyH)
        )
    }
}
