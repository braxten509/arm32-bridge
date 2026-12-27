// Lets games hand the render encoder whole Swift arrays of buffers, textures and samplers.
//
// Used by games that draw with Metal.
// Uses the encoder's C array methods, by their Objective-C selectors.
//
// Main parts, in order: the selectors, and the array methods for each shader stage.

@_exported import Metal
import Foundation

private typealias Objects = UnsafePointer<UnsafeRawPointer?>

@objc private protocol RenderListCalls: NSObjectProtocol {
    @objc(setObjectBuffers:offsets:withRange:)
    func objectBuffers(_ items: Objects, offsets: UnsafePointer<Int>, range: NSRange)
    @objc(setObjectTextures:withRange:)
    func objectTextures(_ items: Objects, range: NSRange)
    @objc(setObjectSamplerStates:withRange:)
    func objectSamplers(_ items: Objects, range: NSRange)
    @objc(setObjectSamplerStates:lodMinClamps:lodMaxClamps:withRange:)
    func objectSamplers(
        _ items: Objects, low: UnsafePointer<Float>, high: UnsafePointer<Float>, range: NSRange)
    @objc(setMeshBuffers:offsets:withRange:)
    func meshBuffers(_ items: Objects, offsets: UnsafePointer<Int>, range: NSRange)
    @objc(setMeshTextures:withRange:)
    func meshTextures(_ items: Objects, range: NSRange)
    @objc(setMeshSamplerStates:withRange:)
    func meshSamplers(_ items: Objects, range: NSRange)
    @objc(setMeshSamplerStates:lodMinClamps:lodMaxClamps:withRange:)
    func meshSamplers(
        _ items: Objects, low: UnsafePointer<Float>, high: UnsafePointer<Float>, range: NSRange)
    @objc(setVertexBuffers:offsets:attributeStrides:withRange:)
    func vertexBuffers(
        _ items: Objects, offsets: UnsafePointer<Int>, strides: UnsafePointer<Int>, range: NSRange)
}

extension MTLRenderCommandEncoder {
    private var listCalls: any RenderListCalls { unsafeBitCast(self, to: (any RenderListCalls).self) }

    public func setObjectBuffers(_ buffers: [(any MTLBuffer)?], offsets: [Int], range: Range<Int>) {
        precondition(buffers.count >= range.count && offsets.count >= range.count)
        withObjectList(buffers) { items in
            withNumberList(offsets) { listCalls.objectBuffers(items, offsets: $0, range: NSRange(range)) }
        }
    }

    public func setObjectTextures(_ textures: [(any MTLTexture)?], range: Range<Int>) {
        precondition(textures.count >= range.count)
        withObjectList(textures) { listCalls.objectTextures($0, range: NSRange(range)) }
    }

    public func setObjectSamplerStates(_ samplers: [(any MTLSamplerState)?], range: Range<Int>) {
        precondition(samplers.count >= range.count)
        withObjectList(samplers) { listCalls.objectSamplers($0, range: NSRange(range)) }
    }

    public func setObjectSamplerStates(
        _ samplers: [(any MTLSamplerState)?], lodMinClamps: [Float], lodMaxClamps: [Float], range: Range<Int>
    ) {
        precondition(samplers.count >= range.count)
        precondition(lodMinClamps.count >= range.count && lodMaxClamps.count >= range.count)
        withObjectList(samplers) { items in
            withNumberList(lodMinClamps) { low in
                withNumberList(lodMaxClamps) { high in
                    listCalls.objectSamplers(items, low: low, high: high, range: NSRange(range))
                }
            }
        }
    }

    public func setMeshBuffers(_ buffers: [(any MTLBuffer)?], offsets: [Int], range: Range<Int>) {
        precondition(buffers.count >= range.count && offsets.count >= range.count)
        withObjectList(buffers) { items in
            withNumberList(offsets) { listCalls.meshBuffers(items, offsets: $0, range: NSRange(range)) }
        }
    }

    public func setMeshTextures(_ textures: [(any MTLTexture)?], range: Range<Int>) {
        precondition(textures.count >= range.count)
        withObjectList(textures) { listCalls.meshTextures($0, range: NSRange(range)) }
    }

    public func setMeshSamplerStates(_ samplers: [(any MTLSamplerState)?], range: Range<Int>) {
        precondition(samplers.count >= range.count)
        withObjectList(samplers) { listCalls.meshSamplers($0, range: NSRange(range)) }
    }

    public func setMeshSamplerStates(
        _ samplers: [(any MTLSamplerState)?], lodMinClamps: [Float], lodMaxClamps: [Float], range: Range<Int>
    ) {
        precondition(samplers.count >= range.count)
        precondition(lodMinClamps.count >= range.count && lodMaxClamps.count >= range.count)
        withObjectList(samplers) { items in
            withNumberList(lodMinClamps) { low in
                withNumberList(lodMaxClamps) { high in
                    listCalls.meshSamplers(items, low: low, high: high, range: NSRange(range))
                }
            }
        }
    }

    public func setVertexBuffers(
        _ buffers: [(any MTLBuffer)?], offsets: [Int], attributeStrides: [Int], range: Range<Int>
    ) {
        precondition(buffers.count >= range.count && offsets.count >= range.count)
        precondition(attributeStrides.count >= range.count)
        withObjectList(buffers) { items in
            withNumberList(offsets) { starts in
                withNumberList(attributeStrides) { strides in
                    listCalls.vertexBuffers(items, offsets: starts, strides: strides, range: NSRange(range))
                }
            }
        }
    }
}
