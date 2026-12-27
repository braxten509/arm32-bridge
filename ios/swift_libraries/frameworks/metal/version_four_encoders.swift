// Adds Swift forms to the Metal 4 encoders, queue and command buffer.
//
// Used by games that use Metal 4.
// Uses the objects' Objective-C selectors.
//
// Main parts, in order: the selectors, render and compute encoders, barriers, the queue, the command
// buffer, counter heaps, and sample positions.

@_exported import Metal
import Foundation

private typealias Objects = UnsafePointer<UnsafeRawPointer?>

@objc private protocol EncoderCalls: NSObjectProtocol {
    @objc(setViewports:count:)
    func setViewports(_ items: UnsafeRawPointer, count: Int)
    @objc(setScissorRects:count:)
    func setScissorRects(_ items: UnsafeRawPointer, count: Int)
    @objc(setVertexAmplificationCount:viewMappings:)
    func setAmplification(_ count: Int, mappings: UnsafeRawPointer?)
    @objc(setDepthTestMinBound:maxBound:)
    func setDepthTest(minimum: Float, maximum: Float)
    @objc(executeCommandsInBuffer:withRange:)
    func execute(_ buffer: AnyObject, range: NSRange)
    @objc(copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:
        toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:options:)
    func copy(
        texture: AnyObject, slice: Int, level: Int, origin: MTLOrigin, size: MTLSize, buffer: AnyObject,
        offset: Int, bytesPerRow: Int, bytesPerImage: Int, options: MTLBlitOption)
    @objc(copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:
        toTexture:destinationSlice:destinationLevel:destinationOrigin:options:)
    func copy(
        buffer: AnyObject, offset: Int, bytesPerRow: Int, bytesPerImage: Int, size: MTLSize, texture: AnyObject,
        slice: Int, level: Int, origin: MTLOrigin, options: MTLBlitOption)
    @objc(fillBuffer:range:value:)
    func fill(_ buffer: AnyObject, range: NSRange, value: UInt8)
    @objc(copyIndirectCommandBuffer:sourceRange:destination:destinationIndex:)
    func copyCommands(_ buffer: AnyObject, range: NSRange, destination: AnyObject, index: Int)
    @objc(resetCommandsInBuffer:withRange:)
    func reset(_ buffer: AnyObject, range: NSRange)
    @objc(optimizeIndirectCommandBuffer:withRange:)
    func optimize(_ buffer: AnyObject, range: NSRange)
    @objc(barrierAfterQueueStages:beforeStages:visibilityOptions:)
    func barrier(afterQueue: MTLStages, before: MTLStages, visibility: MTL4VisibilityOptions)
    @objc(barrierAfterStages:beforeQueueStages:visibilityOptions:)
    func barrier(after: MTLStages, beforeQueue: MTLStages, visibility: MTL4VisibilityOptions)
    @objc(barrierAfterEncoderStages:beforeEncoderStages:visibilityOptions:)
    func barrier(afterEncoder: MTLStages, beforeEncoder: MTLStages, visibility: MTL4VisibilityOptions)
}

@objc private protocol QueueCalls: NSObjectProtocol {
    @objc(commit:count:)
    func commit(_ items: Objects, count: Int)
    @objc(commit:count:options:)
    func commit(_ items: Objects, count: Int, options: AnyObject)
    @objc(addResidencySets:count:)
    func addResidencySets(_ items: Objects, count: Int)
    @objc(removeResidencySets:count:)
    func removeResidencySets(_ items: Objects, count: Int)
    @objc(useResidencySets:count:)
    func useResidencySets(_ items: Objects, count: Int)
    @objc(updateTextureMappings:heap:operations:count:)
    func updateTexture(_ texture: AnyObject, heap: AnyObject?, operations: UnsafeRawPointer, count: Int)
    @objc(updateBufferMappings:heap:operations:count:)
    func updateBuffer(_ buffer: AnyObject, heap: AnyObject?, operations: UnsafeRawPointer, count: Int)
    @objc(copyTextureMappingsFromTexture:toTexture:operations:count:)
    func copyTexture(_ source: AnyObject, to destination: AnyObject, operations: UnsafeRawPointer, count: Int)
    @objc(copyBufferMappingsFromBuffer:toBuffer:operations:count:)
    func copyBuffer(_ source: AnyObject, to destination: AnyObject, operations: UnsafeRawPointer, count: Int)
    @objc(resolveCounterHeap:withRange:intoBuffer:waitFence:updateFence:)
    func resolve(
        _ heap: AnyObject, range: NSRange, buffer: MTL4BufferRange, wait: AnyObject?, update: AnyObject?)
    @objc(resolveCounterRange:)
    func resolveCounters(_ range: NSRange) -> NSData?
    @objc(invalidateCounterRange:)
    func invalidateCounters(_ range: NSRange)
    @objc(setSamplePositions:count:)
    func setSamplePositions(_ positions: UnsafeRawPointer?, count: Int)
    @objc(getSamplePositions:count:)
    func getSamplePositions(_ positions: UnsafeMutableRawPointer?, count: Int) -> Int
}

private func encoder(_ object: AnyObject) -> any EncoderCalls {
    unsafeBitCast(object, to: (any EncoderCalls).self)
}

private func queue(_ object: AnyObject) -> any QueueCalls {
    unsafeBitCast(object, to: (any QueueCalls).self)
}

extension MTL4RenderCommandEncoder {
    public func setViewports(_ viewports: [MTLViewport]) {
        withNumberList(viewports) { encoder(self).setViewports(UnsafeRawPointer($0), count: viewports.count) }
    }

    public func setScissorRects(_ scissorRects: [MTLScissorRect]) {
        withNumberList(scissorRects) {
            encoder(self).setScissorRects(UnsafeRawPointer($0), count: scissorRects.count)
        }
    }

    public func setVertexAmplificationCount(_ count: Int) {
        encoder(self).setAmplification(count, mappings: nil)
    }

    public func setVertexAmplificationCount(_ viewMappings: [MTLVertexAmplificationViewMapping]) {
        withNumberList(viewMappings) {
            encoder(self).setAmplification(viewMappings.count, mappings: UnsafeRawPointer($0))
        }
    }

    public func setDepthTestBounds(_ bounds: ClosedRange<Float>) {
        encoder(self).setDepthTest(minimum: bounds.lowerBound, maximum: bounds.upperBound)
    }

    public func executeCommands(buffer: any MTLIndirectCommandBuffer, range: Range<Int>) {
        encoder(self).execute(buffer as AnyObject, range: NSRange(range))
    }
}

extension MTL4ComputeCommandEncoder {
    public func executeCommands(buffer: any MTLIndirectCommandBuffer, range: Range<Int>) {
        encoder(self).execute(buffer as AnyObject, range: NSRange(range))
    }

    public func copy(
        sourceTexture: any MTLTexture, sourceSlice: Int, sourceLevel: Int, sourceOrigin: MTLOrigin,
        sourceSize: MTLSize, destinationBuffer: any MTLBuffer, destinationOffset: Int,
        destinationBytesPerRow: Int, destinationBytesPerImage: Int, options: MTLBlitOption = []
    ) {
        encoder(self).copy(
            texture: sourceTexture as AnyObject, slice: sourceSlice, level: sourceLevel, origin: sourceOrigin,
            size: sourceSize, buffer: destinationBuffer as AnyObject, offset: destinationOffset,
            bytesPerRow: destinationBytesPerRow, bytesPerImage: destinationBytesPerImage, options: options)
    }

    public func copy(
        sourceBuffer: any MTLBuffer, sourceOffset: Int, sourceBytesPerRow: Int, sourceBytesPerImage: Int,
        sourceSize: MTLSize, destinationTexture: any MTLTexture, destinationSlice: Int, destinationLevel: Int,
        destinationOrigin: MTLOrigin, options: MTLBlitOption = []
    ) {
        encoder(self).copy(
            buffer: sourceBuffer as AnyObject, offset: sourceOffset, bytesPerRow: sourceBytesPerRow,
            bytesPerImage: sourceBytesPerImage, size: sourceSize, texture: destinationTexture as AnyObject,
            slice: destinationSlice, level: destinationLevel, origin: destinationOrigin, options: options)
    }

    public func fill(buffer: any MTLBuffer, range: Range<Int>, value: UInt8) {
        encoder(self).fill(buffer as AnyObject, range: NSRange(range), value: value)
    }

    public func copyCommands(
        sourceBuffer: any MTLIndirectCommandBuffer, sourceRange: Range<Int>,
        destinationBuffer: any MTLIndirectCommandBuffer, destinationIndex: Int
    ) {
        encoder(self).copyCommands(
            sourceBuffer as AnyObject, range: NSRange(sourceRange), destination: destinationBuffer as AnyObject,
            index: destinationIndex)
    }

    public func resetCommands(buffer: any MTLIndirectCommandBuffer, range: Range<Int>) {
        encoder(self).reset(buffer as AnyObject, range: NSRange(range))
    }

    public func optimizeCommands(buffer: any MTLIndirectCommandBuffer, range: Range<Int>) {
        encoder(self).optimize(buffer as AnyObject, range: NSRange(range))
    }
}

extension MTL4CommandEncoder {
    public func barrier(
        afterQueueStages: MTLStages, beforeStages: MTLStages, visibilityOptions: MTL4VisibilityOptions = [.device]
    ) {
        encoder(self).barrier(afterQueue: afterQueueStages, before: beforeStages, visibility: visibilityOptions)
    }

    public func barrier(
        afterStages: MTLStages, beforeQueueStages: MTLStages, visibilityOptions: MTL4VisibilityOptions = [.device]
    ) {
        encoder(self).barrier(after: afterStages, beforeQueue: beforeQueueStages, visibility: visibilityOptions)
    }

    public func barrier(
        afterEncoderStages: MTLStages, beforeEncoderStages: MTLStages,
        visibilityOptions: MTL4VisibilityOptions = [.device]
    ) {
        encoder(self).barrier(
            afterEncoder: afterEncoderStages, beforeEncoder: beforeEncoderStages, visibility: visibilityOptions)
    }
}

extension MTL4CommandQueue {
    public func commit(_ commandBuffers: [any MTL4CommandBuffer], options: MTL4CommitOptions? = nil) {
        withObjectList(commandBuffers) { items in
            if let options {
                queue(self).commit(items, count: commandBuffers.count, options: options)
            } else {
                queue(self).commit(items, count: commandBuffers.count)
            }
        }
    }

    public func addResidencySets(_ residencySets: [any MTLResidencySet]) {
        withObjectList(residencySets) { queue(self).addResidencySets($0, count: residencySets.count) }
    }

    public func removeResidencySets(_ residencySets: [any MTLResidencySet]) {
        withObjectList(residencySets) { queue(self).removeResidencySets($0, count: residencySets.count) }
    }

    public func updateMappings(
        texture: any MTLTexture, heap: (any MTLHeap)?, operations: [MTL4UpdateSparseTextureMappingOperation]
    ) {
        withNumberList(operations) {
            queue(self).updateTexture(
                texture as AnyObject, heap: heap as AnyObject?, operations: UnsafeRawPointer($0),
                count: operations.count)
        }
    }

    public func updateMappings(
        buffer: any MTLBuffer, heap: (any MTLHeap)?, operations: [MTL4UpdateSparseBufferMappingOperation]
    ) {
        withNumberList(operations) {
            queue(self).updateBuffer(
                buffer as AnyObject, heap: heap as AnyObject?, operations: UnsafeRawPointer($0),
                count: operations.count)
        }
    }

    public func copyMappings(
        sourceTexture: any MTLTexture, destinationTexture: any MTLTexture,
        operations: [MTL4CopySparseTextureMappingOperation]
    ) {
        withNumberList(operations) {
            queue(self).copyTexture(
                sourceTexture as AnyObject, to: destinationTexture as AnyObject, operations: UnsafeRawPointer($0),
                count: operations.count)
        }
    }

    public func copyMappings(
        sourceBuffer: any MTLBuffer, destinationBuffer: any MTLBuffer,
        operations: [MTL4CopySparseBufferMappingOperation]
    ) {
        withNumberList(operations) {
            queue(self).copyBuffer(
                sourceBuffer as AnyObject, to: destinationBuffer as AnyObject, operations: UnsafeRawPointer($0),
                count: operations.count)
        }
    }
}

extension MTL4CommandBuffer {
    public func useResidencySets(_ residencySets: [any MTLResidencySet]) {
        withObjectList(residencySets) { queue(self).useResidencySets($0, count: residencySets.count) }
    }

    public func resolveCounterHeap(
        _ counterHeap: any MTL4CounterHeap, range: Range<Int>, buffer: MTL4BufferRange,
        fenceToWait: (any MTLFence)? = nil, fenceToUpdate: (any MTLFence)? = nil
    ) {
        queue(self).resolve(
            counterHeap as AnyObject, range: NSRange(range), buffer: buffer, wait: fenceToWait as AnyObject?,
            update: fenceToUpdate as AnyObject?)
    }
}

extension MTL4CounterHeap {
    public func resolveCounterRange(_ range: Range<Int>) throws -> Data? {
        queue(self).resolveCounters(NSRange(range)) as Data?
    }

    public func invalidateCounterRange(_ range: Range<Int>) {
        queue(self).invalidateCounters(NSRange(range))
    }
}

extension MTL4RenderPassDescriptor {
    public var samplePositions: [MTLSamplePosition] {
        get {
            let count = queue(self).getSamplePositions(nil, count: 0)
            var positions = Array(repeating: MTLSamplePosition(x: 0, y: 0), count: count)
            positions.withUnsafeMutableBytes {
                _ = queue(self).getSamplePositions($0.baseAddress, count: count)
            }
            return positions
        }
        set(positions) {
            withNumberList(positions) {
                queue(self).setSamplePositions(UnsafeRawPointer($0), count: positions.count)
            }
        }
    }
}
