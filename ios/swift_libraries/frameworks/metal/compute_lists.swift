// Gives the compute, argument and acceleration encoders and the function tables their array methods.
//
// Used by games that run compute work with Metal.
// Uses the C array methods of each object, by their Objective-C selectors.
//
// Main parts, in order: the selectors, compute, argument encoders, acceleration structures, and tables.

@_exported import Metal
import Foundation

private typealias Objects = UnsafePointer<UnsafeRawPointer?>

@objc private protocol ComputeListCalls: NSObjectProtocol {
    @objc(useResources:count:usage:)
    func useResources(_ items: Objects, count: Int, usage: MTLResourceUsage)
    @objc(useHeaps:count:)
    func useHeaps(_ items: Objects, count: Int)
    @objc(setBuffers:offsets:withRange:)
    func setBuffers(_ items: Objects, offsets: UnsafePointer<Int>, range: NSRange)
    @objc(setBuffers:offsets:attributeStrides:withRange:)
    func setBuffers(_ items: Objects, offsets: UnsafePointer<Int>, strides: UnsafePointer<Int>, range: NSRange)
    @objc(setTextures:withRange:)
    func setTextures(_ items: Objects, range: NSRange)
    @objc(setSamplerStates:withRange:)
    func setSamplers(_ items: Objects, range: NSRange)
    @objc(setSamplerStates:lodMinClamps:lodMaxClamps:withRange:)
    func setSamplers(_ items: Objects, low: UnsafePointer<Float>, high: UnsafePointer<Float>, range: NSRange)
    @objc(memoryBarrierWithResources:count:)
    func barrier(_ items: Objects, count: Int)
    @objc(setVisibleFunctionTables:withBufferRange:)
    func setVisibleTables(_ items: Objects, range: NSRange)
    @objc(setIntersectionFunctionTables:withBufferRange:)
    func setIntersectionTables(_ items: Objects, range: NSRange)
}

@objc private protocol ArgumentListCalls: NSObjectProtocol {
    @objc(setBuffers:offsets:withRange:)
    func setBuffers(_ items: Objects, offsets: UnsafePointer<Int>, range: NSRange)
    @objc(setTextures:withRange:)
    func setTextures(_ items: Objects, range: NSRange)
    @objc(setSamplerStates:withRange:)
    func setSamplers(_ items: Objects, range: NSRange)
    @objc(setRenderPipelineStates:withRange:)
    func setRenderPipelines(_ items: Objects, range: NSRange)
    @objc(setIndirectCommandBuffers:withRange:)
    func setIndirectBuffers(_ items: Objects, range: NSRange)
    @objc(setVisibleFunctionTables:withRange:)
    func setVisibleTables(_ items: Objects, range: NSRange)
    @objc(setIntersectionFunctionTables:withRange:)
    func setIntersectionTables(_ items: Objects, range: NSRange)
    @objc(setDepthStencilStates:withRange:)
    func setDepthStencils(_ items: Objects, range: NSRange)
}

@objc private protocol TableListCalls: NSObjectProtocol {
    @objc(setFunctions:withRange:)
    func setFunctions(_ items: Objects, range: NSRange)
    @objc(setBuffers:offsets:withRange:)
    func setBuffers(_ items: Objects, offsets: UnsafePointer<Int>, range: NSRange)
    @objc(setVisibleFunctionTables:withBufferRange:)
    func setVisibleTables(_ items: Objects, range: NSRange)
}

extension MTLComputeCommandEncoder {
    private var listCalls: any ComputeListCalls { unsafeBitCast(self, to: (any ComputeListCalls).self) }

    public func setBuffers(
        _ buffers: [(any MTLBuffer)?], offsets: [Int], attributeStrides: [Int], range: Range<Int>
    ) {
        precondition(buffers.count >= range.count && offsets.count >= range.count)
        precondition(attributeStrides.count >= range.count)
        withObjectList(buffers) { items in
            withNumberList(offsets) { starts in
                withNumberList(attributeStrides) { strides in
                    listCalls.setBuffers(items, offsets: starts, strides: strides, range: NSRange(range))
                }
            }
        }
    }

    @_alwaysEmitIntoClient public func executeCommands(
        in indirectCommandBuffer: any MTLIndirectCommandBuffer, with executionRange: NSRange
    ) {
        __executeCommands(in: indirectCommandBuffer, with: executionRange)
    }

    @_alwaysEmitIntoClient public func executeCommands(
        in indirectCommandbuffer: any MTLIndirectCommandBuffer, indirectBuffer indirectRangeBuffer: any MTLBuffer,
        indirectBufferOffset: Int
    ) {
        __executeCommands(
            in: indirectCommandbuffer, indirectBuffer: indirectRangeBuffer,
            indirectBufferOffset: indirectBufferOffset)
    }

    @_alwaysEmitIntoClient public func executeCommandsInBuffer(
        _ buffer: any MTLIndirectCommandBuffer, range: Range<Int>
    ) {
        __executeCommands(in: buffer, with: NSRange(location: range.lowerBound, length: range.count))
    }

    @_alwaysEmitIntoClient public func executeCommandsInBuffer(
        _ buffer: any MTLIndirectCommandBuffer, indirectBuffer indirectRangeBuffer: any MTLBuffer, offset: Int
    ) {
        __executeCommands(in: buffer, indirectBuffer: indirectRangeBuffer, indirectBufferOffset: offset)
    }

    public func setVisibleFunctionTables(
        _ visibleFunctionTables: [(any MTLVisibleFunctionTable)?], bufferRange: Range<Int>
    ) {
        precondition(visibleFunctionTables.count >= bufferRange.count)
        withObjectList(visibleFunctionTables) { listCalls.setVisibleTables($0, range: NSRange(bufferRange)) }
    }

    public func setIntersectionFunctionTables(
        _ intersectionFunctionTables: [(any MTLIntersectionFunctionTable)?], bufferRange: Range<Int>
    ) {
        precondition(intersectionFunctionTables.count >= bufferRange.count)
        withObjectList(intersectionFunctionTables) {
            listCalls.setIntersectionTables($0, range: NSRange(bufferRange))
        }
    }
}

extension MTLArgumentEncoder {
    private var listCalls: any ArgumentListCalls { unsafeBitCast(self, to: (any ArgumentListCalls).self) }

    public func setRenderPipelineStates(_ pipelines: [(any MTLRenderPipelineState)?], range: Range<Int>) {
        precondition(pipelines.count >= range.count)
        withObjectList(pipelines) { listCalls.setRenderPipelines($0, range: NSRange(range)) }
    }

    @_alwaysEmitIntoClient public func setComputePipelineState(
        _ pipeline: (any MTLComputePipelineState)?, at index: Int
    ) {
        setComputePipelineState(pipeline, index: index)
    }

    @_alwaysEmitIntoClient public func setComputePipelineStates(
        _ pipelines: UnsafePointer<(any MTLComputePipelineState)?>, with range: NSRange
    ) {
        __setComputePipelineStates(pipelines, with: range)
    }

    @_alwaysEmitIntoClient public func setComputePipelineStates(
        _ pipelines: [(any MTLComputePipelineState)?], range: Range<Int>
    ) {
        __setComputePipelineStates(pipelines, with: NSRange(location: range.lowerBound, length: range.count))
    }

    public func setVisibleFunctionTables(
        _ visibleFunctionTables: [(any MTLVisibleFunctionTable)?], range: Range<Int>
    ) {
        precondition(visibleFunctionTables.count >= range.count)
        withObjectList(visibleFunctionTables) { listCalls.setVisibleTables($0, range: NSRange(range)) }
    }

    public func setIntersectionFunctionTables(
        _ intersectionFunctionTables: [(any MTLIntersectionFunctionTable)?], range: Range<Int>
    ) {
        precondition(intersectionFunctionTables.count >= range.count)
        withObjectList(intersectionFunctionTables) {
            listCalls.setIntersectionTables($0, range: NSRange(range))
        }
    }

    public func setDepthStencilStates(_ depthStencilStates: [(any MTLDepthStencilState)?], range: Range<Int>) {
        precondition(depthStencilStates.count >= range.count)
        withObjectList(depthStencilStates) { listCalls.setDepthStencils($0, range: NSRange(range)) }
    }
}

extension MTLAccelerationStructureCommandEncoder {
    public func useResources(_ resources: [any MTLResource], usage: MTLResourceUsage) {
        let calls = unsafeBitCast(self, to: (any ComputeListCalls).self)
        withObjectList(resources) { calls.useResources($0, count: resources.count, usage: usage) }
    }

    public func useHeaps(_ heaps: [any MTLHeap]) {
        let calls = unsafeBitCast(self, to: (any ComputeListCalls).self)
        withObjectList(heaps) { calls.useHeaps($0, count: heaps.count) }
    }
}

extension MTLVisibleFunctionTable {
    public func setFunctions(_ functions: [(any MTLFunctionHandle)?], range: Range<Int>) {
        precondition(functions.count >= range.count)
        let calls = unsafeBitCast(self, to: (any TableListCalls).self)
        withObjectList(functions) { calls.setFunctions($0, range: NSRange(range)) }
    }
}

extension MTLIntersectionFunctionTable {
    private var listCalls: any TableListCalls { unsafeBitCast(self, to: (any TableListCalls).self) }

    public func setBuffers(_ buffers: [(any MTLBuffer)?], offsets: [Int], range: Range<Int>) {
        precondition(buffers.count >= range.count && offsets.count >= range.count)
        withObjectList(buffers) { items in
            withNumberList(offsets) { listCalls.setBuffers(items, offsets: $0, range: NSRange(range)) }
        }
    }

    public func setFunctions(_ functions: [(any MTLFunctionHandle)?], range: Range<Int>) {
        precondition(functions.count >= range.count)
        withObjectList(functions) { listCalls.setFunctions($0, range: NSRange(range)) }
    }

    public func setVisibleFunctionTables(
        _ functionTables: [(any MTLVisibleFunctionTable)?], bufferRange: Range<Int>
    ) {
        precondition(functionTables.count >= bufferRange.count)
        withObjectList(functionTables) { listCalls.setVisibleTables($0, range: NSRange(bufferRange)) }
    }
}
