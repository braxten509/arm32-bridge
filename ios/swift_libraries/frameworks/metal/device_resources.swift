// Adds Swift forms to Metal's device, textures, counters, logs and residency sets.
//
// Used by games that make and copy Metal resources.
// Uses the objects' Objective-C selectors.
//
// Main parts, in order: counter copies, logs, residency sets, the device, texture views and counters,
// indirect commands, and compression.

@_exported import Metal
import Foundation

private typealias Objects = UnsafePointer<UnsafeRawPointer?>

@objc private protocol BlitCalls: NSObjectProtocol {
    @objc(resolveCounters:inRange:destinationBuffer:destinationOffset:)
    func resolve(_ samples: AnyObject, range: NSRange, destination: AnyObject, offset: Int)
}

@objc private protocol DeviceCalls: NSObjectProtocol {
    @objc(sampleTimestamps:gpuTimestamp:)
    func sampleTimestamps(_ processor: UnsafeMutablePointer<UInt64>, graphics: UnsafeMutablePointer<UInt64>)
    @objc(newRenderPipelineStateWithMeshDescriptor:options:reflection:error:)
    func meshPipeline(
        _ descriptor: AnyObject, options: MTLPipelineOption,
        reflection: AutoreleasingUnsafeMutablePointer<AnyObject?>,
        error: AutoreleasingUnsafeMutablePointer<NSError?>
    ) -> Unmanaged<AnyObject>?
}

@objc private protocol ResourceCalls: NSObjectProtocol {
    @objc(newTextureViewWithPixelFormat:textureType:levels:slices:swizzle:)
    func textureView(
        _ format: UInt, type: UInt, levels: NSRange, slices: NSRange, swizzle: MTLTextureSwizzleChannels
    ) -> Unmanaged<AnyObject>?
    @objc(resolveCounterRange:)
    func resolveCounters(_ range: NSRange) -> NSData?
    @objc(addAllocations:count:)
    func addAllocations(_ items: Objects, count: Int)
    @objc(removeAllocations:count:)
    func removeAllocations(_ items: Objects, count: Int)
    @objc(addResidencySets:count:)
    func addResidencySets(_ items: Objects, count: Int)
    @objc(removeResidencySets:count:)
    func removeResidencySets(_ items: Objects, count: Int)
    @objc(useResidencySets:count:)
    func useResidencySets(_ items: Objects, count: Int)
    var logs: AnyObject? { get }
}

extension MTLBlitCommandEncoder {
    private var blitCalls: any BlitCalls { unsafeBitCast(self, to: (any BlitCalls).self) }

    public func resolveCounters(
        _ sampleBuffer: any MTLCounterSampleBuffer, range: Range<Int>, destinationBuffer: any MTLBuffer,
        destinationOffset: Int
    ) {
        blitCalls.resolve(
            sampleBuffer as AnyObject, range: NSRange(range), destination: destinationBuffer as AnyObject,
            offset: destinationOffset)
    }
}

public struct MTLLogContainer: Sequence {
    public typealias Element = MTLFunctionLog

    private let logs: AnyObject?

    fileprivate init(_ logs: AnyObject?) { self.logs = logs }

    public struct Iterator: IteratorProtocol {
        private var base: NSFastEnumerationIterator?

        fileprivate init(_ logs: AnyObject?) {
            base = (logs as? NSFastEnumeration).map { NSFastEnumerationIterator($0) }
        }

        public mutating func next() -> (any MTLFunctionLog)? {
            base?.next() as? any MTLFunctionLog
        }

        public typealias Element = any MTLFunctionLog
    }

    public func makeIterator() -> MTLLogContainer.Iterator { Iterator(logs) }
}

extension MTLCommandBuffer {
    private var resourceCalls: any ResourceCalls { unsafeBitCast(self, to: (any ResourceCalls).self) }

    public var logs: MTLLogContainer { MTLLogContainer(resourceCalls.logs) }

    public func useResidencySets(_ residencySets: [any MTLResidencySet]) {
        withObjectList(residencySets) { resourceCalls.useResidencySets($0, count: residencySets.count) }
    }
}

extension MTLCommandQueue {
    private var resourceCalls: any ResourceCalls { unsafeBitCast(self, to: (any ResourceCalls).self) }

    public func addResidencySets(_ residencySets: [any MTLResidencySet]) {
        withObjectList(residencySets) { resourceCalls.addResidencySets($0, count: residencySets.count) }
    }

    public func removeResidencySets(_ residencySets: [any MTLResidencySet]) {
        withObjectList(residencySets) { resourceCalls.removeResidencySets($0, count: residencySets.count) }
    }
}

extension MTLResidencySet {
    private var resourceCalls: any ResourceCalls { unsafeBitCast(self, to: (any ResourceCalls).self) }

    public func addAllocations(_ allocations: [any MTLAllocation]) {
        withObjectList(allocations) { resourceCalls.addAllocations($0, count: allocations.count) }
    }

    public func removeAllocations(_ allocations: [any MTLAllocation]) {
        withObjectList(allocations) { resourceCalls.removeAllocations($0, count: allocations.count) }
    }
}

extension MTLDevice {
    private var deviceCalls: any DeviceCalls { unsafeBitCast(self, to: (any DeviceCalls).self) }

    public func sampleTimestamps() -> (cpu: MTLTimestamp, gpu: MTLTimestamp) {
        var processor: UInt64 = 0
        var graphics: UInt64 = 0
        deviceCalls.sampleTimestamps(&processor, graphics: &graphics)
        return (MTLTimestamp(processor), MTLTimestamp(graphics))
    }

    @_alwaysEmitIntoClient public func makeLibrary(data: DispatchData) throws -> any MTLLibrary {
        try makeLibrary(data: data as __DispatchData)
    }

    @_alwaysEmitIntoClient public func makeComputePipelineState(
        descriptor: MTLComputePipelineDescriptor, options: MTLPipelineOption
    ) throws -> (any MTLComputePipelineState, MTLComputePipelineReflection?) {
        var reflection: MTLAutoreleasedComputePipelineReflection?
        let pipeline = try makeComputePipelineState(
            descriptor: descriptor, options: options, reflection: &reflection)
        return (pipeline, reflection)
    }

    @_alwaysEmitIntoClient public func makeRenderPipelineState(
        descriptor: MTLRenderPipelineDescriptor, options: MTLPipelineOption
    ) throws -> (any MTLRenderPipelineState, MTLRenderPipelineReflection?) {
        var reflection: MTLAutoreleasedRenderPipelineReflection?
        let pipeline = try makeRenderPipelineState(
            descriptor: descriptor, options: options, reflection: &reflection)
        return (pipeline, reflection)
    }

    @_alwaysEmitIntoClient public func makeRenderPipelineState(
        tileDescriptor: MTLTileRenderPipelineDescriptor, options: MTLPipelineOption
    ) throws -> (any MTLRenderPipelineState, MTLRenderPipelineReflection?) {
        var reflection: MTLAutoreleasedRenderPipelineReflection?
        let pipeline = try makeRenderPipelineState(
            tileDescriptor: tileDescriptor, options: options, reflection: &reflection)
        return (pipeline, reflection)
    }

    public func makeRenderPipelineState(
        descriptor: MTLMeshRenderPipelineDescriptor, options: MTLPipelineOption
    ) throws -> (any MTLRenderPipelineState, MTLRenderPipelineReflection?) {
        var reflection: AnyObject?
        var error: NSError?
        let made = deviceCalls.meshPipeline(descriptor, options: options, reflection: &reflection, error: &error)
        guard let pipeline = made?.takeRetainedValue() as? any MTLRenderPipelineState else {
            throw error ?? NSError(domain: MTLLibraryErrorDomain, code: 1)
        }
        return (pipeline, reflection as? MTLRenderPipelineReflection)
    }
}

extension MTLTexture {
    private var resourceCalls: any ResourceCalls { unsafeBitCast(self, to: (any ResourceCalls).self) }

    public func makeTextureView(
        pixelFormat: MTLPixelFormat, textureType: MTLTextureType, levels levelRange: Range<Int>,
        slices sliceRange: Range<Int>, swizzle: MTLTextureSwizzleChannels
    ) -> (any MTLTexture)? {
        let view = resourceCalls.textureView(
            pixelFormat.rawValue, type: textureType.rawValue, levels: NSRange(levelRange),
            slices: NSRange(sliceRange), swizzle: swizzle)
        return view?.takeRetainedValue() as? any MTLTexture
    }
}

extension MTLCounterSampleBuffer {
    public func resolveCounterRange(_ range: Range<Int>) throws -> Data? {
        let calls = unsafeBitCast(self, to: (any ResourceCalls).self)
        return calls.resolveCounters(NSRange(range)) as Data?
    }
}

extension MTLIndirectCommandBuffer {
    @_alwaysEmitIntoClient public func indirectComputeCommand(at Index: Int) -> any MTLIndirectComputeCommand {
        indirectComputeCommandAt(Index)
    }
}

extension MTLIndirectComputeCommand {
    @_alwaysEmitIntoClient public func setStageIn(_ region: MTLRegion) {
        setStageInRegion(region)
    }

    @_alwaysEmitIntoClient public func setThreadgroupMemoryLength(_ length: Int, at index: Int) {
        setThreadgroupMemoryLength(length, index: index)
    }
}

@_silgen_name("MTLIOCreateCompressionContext")
private func libraryCompressionContext(
    _ path: UnsafePointer<CChar>, _ type: Int, _ chunkSize: Int
) -> UnsafeMutableRawPointer?

public func MTLIOCreateCompressionContext(
    _ path: String, _ type: MTLIOCompressionMethod, _ chunkSize: Int
) -> MTLIOCompressionContext? {
    path.withCString { libraryCompressionContext($0, type.rawValue, chunkSize) }
}
