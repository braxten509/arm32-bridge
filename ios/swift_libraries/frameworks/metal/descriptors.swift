// Adds Swift forms to Metal's rasterization rate, tensor, view and pipeline descriptors.
//
// Used by games that configure variable rates, tensors and texture views.
// Uses the descriptors' Objective-C selectors.
//
// Main parts, in order: rate samples, rate layers and maps, attachment maps, tensor shapes, texture view
// ranges, view pools, and machine learning inputs.

@_exported import Metal
import Foundation

@objc private protocol DescriptorCalls: NSObjectProtocol {
    @objc(objectAtIndexedSubscript:)
    func number(at index: Int) -> NSNumber
    @objc(setObject:atIndexedSubscript:)
    func setNumber(_ value: NSNumber, at index: Int)
    @objc(setLayer:atIndex:)
    func setLayer(_ layer: AnyObject?, at index: Int)
    @objc(setScreenSize:)
    func setScreenSize(_ size: MTLSize)
    @objc(setLabel:)
    func setLabel(_ label: String?)
    @objc(getPhysicalIndexForLogicalIndex:)
    func physicalIndex(for logical: Int) -> Int
    @objc(setPhysicalIndex:forLogicalIndex:)
    func setPhysicalIndex(_ physical: Int, for logical: Int)
    var rank: Int { get }
    @objc(extentAtDimensionIndex:)
    func extent(at index: Int) -> Int
    @objc(levelRange)
    func levels() -> NSRange
    @objc(setLevelRange:)
    func setLevels(_ range: NSRange)
    @objc(sliceRange)
    func slices() -> NSRange
    @objc(setSliceRange:)
    func setSlices(_ range: NSRange)
    @objc(copyResourceViewsFromPool:sourceRange:destinationIndex:)
    func copyViews(_ pool: AnyObject, range: NSRange, destination: Int) -> MTLResourceID
    @objc(setInputDimensions:withRange:)
    func setInputDimensions(_ dimensions: NSArray, range: NSRange)
}

private func calls(_ object: AnyObject) -> any DescriptorCalls {
    unsafeBitCast(object, to: (any DescriptorCalls).self)
}

extension MTLRasterizationRateSampleArray {
    public subscript(index: Int) -> Float {
        get { calls(self).number(at: index).floatValue }
        set { calls(self).setNumber(NSNumber(value: newValue), at: index) }
    }
}

extension MTLRasterizationRateLayerDescriptor {
    public convenience init(horizontal: [Float], vertical: [Float]) {
        let size = MTLSize(width: horizontal.count, height: vertical.count, depth: 0)
        self.init(__sampleCount: size, horizontal: horizontal, vertical: vertical)
    }
}

extension MTLRasterizationRateMapDescriptor {
    public convenience init(screenSize: MTLSize, label: String? = nil) {
        self.init()
        calls(self).setScreenSize(screenSize)
        calls(self).setLabel(label)
    }

    public convenience init(
        screenSize: MTLSize, layer: MTLRasterizationRateLayerDescriptor, label: String? = nil
    ) {
        self.init()
        calls(self).setScreenSize(screenSize)
        calls(self).setLayer(layer, at: 0)
        calls(self).setLabel(label)
    }

    public convenience init(
        screenSize: MTLSize, layers: [MTLRasterizationRateLayerDescriptor], label: String? = nil
    ) {
        self.init()
        calls(self).setScreenSize(screenSize)
        for (index, layer) in layers.enumerated() { calls(self).setLayer(layer, at: index) }
        calls(self).setLabel(label)
    }
}

extension MTLLogicalToPhysicalColorAttachmentMap {
    public subscript(logicalIndex: Int) -> Int {
        get { calls(self).physicalIndex(for: logicalIndex) }
        set(physicalIndex) { calls(self).setPhysicalIndex(physicalIndex, for: logicalIndex) }
    }
}

extension MTLTensorExtents {
    public convenience init?(_ values: [Int]) {
        self.init(__rank: values.count, values: values)
    }

    public var extents: [Int] {
        let shape = calls(self)
        return (0..<shape.rank).map { shape.extent(at: $0) }
    }
}

extension MTLTextureViewDescriptor {
    public var levelRange: Range<Int> {
        get { Range(calls(self).levels()) ?? 0..<0 }
        set(value) { calls(self).setLevels(NSRange(value)) }
    }

    public var sliceRange: Range<Int> {
        get { Range(calls(self).slices()) ?? 0..<0 }
        set(value) { calls(self).setSlices(NSRange(value)) }
    }
}

extension MTLResourceViewPool {
    public func copyResourceViews(
        sourcePool: any MTLResourceViewPool, sourceRange: Range<Int>, destinationIndex: Int
    ) -> MTLResourceID {
        calls(self).copyViews(sourcePool as AnyObject, range: NSRange(sourceRange), destination: destinationIndex)
    }
}

extension MTL4MachineLearningPipelineDescriptor {
    public func setInputDimensions(_ dimensions: [MTLTensorExtents], bufferIndex: Int) {
        let range = NSRange(location: bufferIndex, length: dimensions.count)
        calls(self).setInputDimensions(dimensions as NSArray, range: range)
    }
}

@usableFromInline
@objc internal protocol __MTLObjCProxy: NSObjectProtocol {
    @objc(__waitUntilScheduledAsync:)
    func __waitUntilScheduledAsync(_: @escaping (any MTLCommandBuffer) -> Void)
    @objc(__waitUntilCompletedAsync:)
    func __waitUntilCompletedAsync(_: @escaping (any MTLCommandBuffer) -> Void)
    @objc(waitUntilScheduled)
    func __waitUntilScheduledSync()
    @objc(waitUntilCompleted)
    func __waitUntilCompletedSync()
}
