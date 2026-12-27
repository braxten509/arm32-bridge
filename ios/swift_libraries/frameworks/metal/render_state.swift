// Gives the render encoder its array methods for resources, views, function tables and barriers.
//
// Used by games that draw with Metal.
// Uses the encoder's C array methods, by their Objective-C selectors.
//
// Main parts, in order: the selectors, resources, views and tests, function tables, and newer forms.

@_exported import Metal
import Foundation

private typealias Objects = UnsafePointer<UnsafeRawPointer?>

@objc private protocol RenderStateCalls: NSObjectProtocol {
    @objc(useResources:count:usage:)
    func useResources(_ items: Objects, count: Int, usage: MTLResourceUsage)
    @objc(useResources:count:usage:stages:)
    func useResources(_ items: Objects, count: Int, usage: MTLResourceUsage, stages: MTLRenderStages)
    @objc(useHeaps:count:)
    func useHeaps(_ items: Objects, count: Int)
    @objc(useHeaps:count:stages:)
    func useHeaps(_ items: Objects, count: Int, stages: MTLRenderStages)
    @objc(setViewports:count:)
    func setViewports(_ items: UnsafeRawPointer, count: Int)
    @objc(setScissorRects:count:)
    func setScissorRects(_ items: UnsafeRawPointer, count: Int)
    @objc(setDepthTestMinBound:maxBound:)
    func setDepthTest(minimum: Float, maximum: Float)
    @objc(memoryBarrierWithResources:count:afterStages:beforeStages:)
    func barrier(_ items: Objects, count: Int, after: MTLRenderStages, before: MTLRenderStages)
    @objc(executeCommandsInBuffer:withRange:)
    func execute(_ buffer: AnyObject, range: NSRange)
    @objc(setVertexVisibleFunctionTables:withBufferRange:)
    func vertexVisibleTables(_ items: Objects, range: NSRange)
    @objc(setFragmentVisibleFunctionTables:withBufferRange:)
    func fragmentVisibleTables(_ items: Objects, range: NSRange)
    @objc(setTileVisibleFunctionTables:withBufferRange:)
    func tileVisibleTables(_ items: Objects, range: NSRange)
    @objc(setVertexIntersectionFunctionTables:withBufferRange:)
    func vertexIntersectionTables(_ items: Objects, range: NSRange)
    @objc(setFragmentIntersectionFunctionTables:withBufferRange:)
    func fragmentIntersectionTables(_ items: Objects, range: NSRange)
    @objc(setTileIntersectionFunctionTables:withBufferRange:)
    func tileIntersectionTables(_ items: Objects, range: NSRange)
}

extension MTLRenderCommandEncoder {
    private var stateCalls: any RenderStateCalls { unsafeBitCast(self, to: (any RenderStateCalls).self) }

    @_alwaysEmitIntoClient public func useResources(
        _ resources: [any MTLResource], usage: MTLResourceUsage, stages: MTLRenderStages
    ) {
        for resource in resources { useResource(resource, usage: usage, stages: stages) }
    }

    @_alwaysEmitIntoClient public func useHeaps(_ heaps: [any MTLHeap], stages: MTLRenderStages) {
        for heap in heaps { useHeap(heap, stages: stages) }
    }

    @_alwaysEmitIntoClient public func use(
        _ resource: any MTLResource, usage: MTLResourceUsage, stages: MTLRenderStages
    ) {
        useResource(resource, usage: usage, stages: stages)
    }

    @_alwaysEmitIntoClient public func use(
        _ resources: UnsafePointer<any MTLResource>, count: Int, usage: MTLResourceUsage, stages: MTLRenderStages
    ) {
        for index in 0..<count { useResource(resources[index], usage: usage, stages: stages) }
    }

    @_alwaysEmitIntoClient public func use(_ heap: any MTLHeap, stages: MTLRenderStages) {
        useHeap(heap, stages: stages)
    }

    @_alwaysEmitIntoClient public func use(
        _ heaps: UnsafePointer<any MTLHeap>, count: Int, stages: MTLRenderStages
    ) {
        for index in 0..<count { useHeap(heaps[index], stages: stages) }
    }

    public func setDepthTestBounds(_ bounds: ClosedRange<Float>) {
        stateCalls.setDepthTest(minimum: bounds.lowerBound, maximum: bounds.upperBound)
    }

    public func memoryBarrier(resources: [any MTLResource], after: MTLRenderStages, before: MTLRenderStages) {
        withObjectList(resources) {
            stateCalls.barrier($0, count: resources.count, after: after, before: before)
        }
    }

    @_alwaysEmitIntoClient public func executeCommandsInBuffer(
        _ buffer: any MTLIndirectCommandBuffer, indirectBuffer indirectRangeBuffer: any MTLBuffer, offset: Int
    ) {
        __executeCommands(in: buffer, indirectBuffer: indirectRangeBuffer, indirectBufferOffset: offset)
    }

    public func setVertexVisibleFunctionTables(
        _ functionTables: [(any MTLVisibleFunctionTable)?], bufferRange: Range<Int>
    ) {
        precondition(functionTables.count >= bufferRange.count)
        withObjectList(functionTables) { stateCalls.vertexVisibleTables($0, range: NSRange(bufferRange)) }
    }

    public func setFragmentVisibleFunctionTables(
        _ functionTables: [(any MTLVisibleFunctionTable)?], bufferRange: Range<Int>
    ) {
        precondition(functionTables.count >= bufferRange.count)
        withObjectList(functionTables) { stateCalls.fragmentVisibleTables($0, range: NSRange(bufferRange)) }
    }

    public func setTileVisibleFunctionTables(
        _ functionTables: [(any MTLVisibleFunctionTable)?], bufferRange: Range<Int>
    ) {
        precondition(functionTables.count >= bufferRange.count)
        withObjectList(functionTables) { stateCalls.tileVisibleTables($0, range: NSRange(bufferRange)) }
    }

    public func setVertexIntersectionFunctionTables(
        _ functionTables: [(any MTLIntersectionFunctionTable)?], bufferRange: Range<Int>
    ) {
        precondition(functionTables.count >= bufferRange.count)
        withObjectList(functionTables) { stateCalls.vertexIntersectionTables($0, range: NSRange(bufferRange)) }
    }

    public func setFragmentIntersectionFunctionTables(
        _ functionTables: [(any MTLIntersectionFunctionTable)?], bufferRange: Range<Int>
    ) {
        precondition(functionTables.count >= bufferRange.count)
        withObjectList(functionTables) { stateCalls.fragmentIntersectionTables($0, range: NSRange(bufferRange)) }
    }

    public func setTileIntersectionFunctionTables(
        _ functionTables: [(any MTLIntersectionFunctionTable)?], bufferRange: Range<Int>
    ) {
        precondition(functionTables.count >= bufferRange.count)
        withObjectList(functionTables) { stateCalls.tileIntersectionTables($0, range: NSRange(bufferRange)) }
    }
}
