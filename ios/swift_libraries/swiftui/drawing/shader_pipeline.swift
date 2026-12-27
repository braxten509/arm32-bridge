// Runs a stitched Metal function over each pixel of a drawing.
//
// Used by shader fills, view effects, and canvas filters.
// Uses the program's Metal library and a small compute kernel.
//
// Main parts, in order: kept pipelines, shader setup, and pixel dispatch.

import CoreGraphics
import Darwin
import Dispatch
import Foundation
import Metal

enum ShaderPipelineError: Error {
    case deviceUnavailable
    case stitchingUnavailable
    case missingFunction(String)
    case cannotRender
}

extension Shader {
    public func compile(as type: UsageType) async throws {
        _ = try ShaderPipeline.made(for: self, type)
    }
}

final class ShaderPipeline {
    /// What a compiled pipeline depends on. The values of the arguments are not part of it, as they change often.
    private struct Kind: Hashable {
        let library: ShaderLibrary.Source
        let function: String
        let kernel: String
    }

    private static let lock = NSLock()
    private static var kept: [Kind: Result<ShaderPipeline, Error>] = [:]

    static func made(for shader: Shader, _ type: Shader.UsageType) throws -> ShaderPipeline {
        let kernel = ShaderKernel(type.kind, shader.arguments)
        let kind = Kind(library: shader.function.library.source, function: shader.function.name, kernel: kernel.source)
        lock.lock()
        defer { lock.unlock() }
        if let known = kept[kind] { return try known.get() }
        let result = Result { try ShaderPipeline(shader.function, kernel) }
        kept[kind] = result
        return try result.get()
    }

    private let device: any MTLDevice
    private let pipeline: any MTLComputePipelineState
    private let functionTable: any MTLVisibleFunctionTable
    private let queue: any MTLCommandQueue

    private init(_ source: ShaderFunction, _ signature: ShaderKernel) throws {
        guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue() else {
            throw ShaderPipelineError.deviceUnavailable
        }
        guard NSClassFromString("MTLStitchedLibraryDescriptor") != nil,
            (device as AnyObject).responds(to: NSSelectorFromString("newLibraryWithStitchedDescriptor:error:")) == true
        else { throw ShaderPipelineError.stitchingUnavailable }

        guard signature.argumentCount <= 14 else { throw ShaderPipelineError.cannotRender }
        let library: any MTLLibrary
        switch source.library.source {
        case let .bundle(bundle): library = try device.makeDefaultLibrary(bundle: bundle)
        case let .url(url): library = try device.makeLibrary(URL: url)
        case let .data(data):
            let bytes = data.withUnsafeBytes { DispatchData(bytes: $0) }
            library = try device.makeLibrary(data: bytes as __DispatchData)
        }
        guard let function = library.makeFunction(name: source.name) else {
            throw ShaderPipelineError.missingFunction(source.name)
        }
        let inputNodes = (0..<signature.parameterCount).map { MTLFunctionStitchingInputNode(argumentIndex: $0) }
        let output = MTLFunctionStitchingFunctionNode(
            name: source.name, arguments: inputNodes, controlDependencies: [])
        let graph = MTLFunctionStitchingGraph(
            functionName: "bridge_stitched_effect", nodes: [output], outputNode: output, attributes: [])
        let stitch = MTLStitchedLibraryDescriptor()
        stitch.functionGraphs = [graph]
        stitch.functions = [function]
        let stitched = try device.makeLibrary(stitchedDescriptor: stitch)
        guard let effect = stitched.makeFunction(name: graph.functionName) else {
            throw ShaderPipelineError.missingFunction(graph.functionName)
        }
        let kernel = try device.makeLibrary(source: signature.source, options: nil)
        let descriptor = MTLComputePipelineDescriptor()
        descriptor.computeFunction = kernel.makeFunction(name: "bridge_effect_pixels")
        let links = MTLLinkedFunctions()
        links.functions = [effect]
        descriptor.linkedFunctions = links
        let pipeline = try device.makeComputePipelineState(descriptor: descriptor, options: [], reflection: nil)
        let tableDescriptor = MTLVisibleFunctionTableDescriptor()
        tableDescriptor.functionCount = 1
        guard let handle = pipeline.functionHandle(function: effect),
            let table = pipeline.makeVisibleFunctionTable(descriptor: tableDescriptor)
        else { throw ShaderPipelineError.cannotRender }
        table.setFunction(handle, index: 0)
        self.device = device
        self.pipeline = pipeline
        self.queue = queue
        self.functionTable = table
    }

    func picture(
        _ shader: Shader, _ input: CGImage?, bounds: CGRect, padding: CGSize, scale: CGFloat,
        environment: EnvironmentValues
    ) throws -> CGImage {
        let whole = CGSize(
            width: bounds.size.width + 2 * padding.width, height: bounds.size.height + 2 * padding.height
        )
        let width = (whole.width * scale).rounded(.up)
        let height = (whole.height * scale).rounded(.up)
        guard width.isFinite, height.isFinite, width > 0, height > 0, width <= 8192, height <= 8192 else {
            throw ShaderPipelineError.cannotRender
        }
        let columns = Int(width)
        let rows = Int(height)
        let source = try texture(columns, rows, image: input)
        let result = try texture(columns, rows, image: nil)
        guard let command = queue.makeCommandBuffer(), let encoder = command.makeComputeCommandEncoder() else {
            throw ShaderPipelineError.cannotRender
        }
        encoder.setComputePipelineState(pipeline)
        encoder.setTexture(source, index: 0)
        encoder.setTexture(result, index: 1)
        encoder.setVisibleFunctionTable(functionTable, bufferIndex: 0)
        let frame: [Float] = [
            Float(bounds.left), Float(bounds.top), Float(bounds.size.width), Float(bounds.size.height),
            Float(padding.width), Float(padding.height), Float(scale), shader.dithersColor ? 1 : 0,
        ]
        frame.withUnsafeBytes { encoder.setBytes($0.baseAddress!, length: $0.count, index: 1) }
        do {
            for (index, argument) in shader.arguments.enumerated() {
                try put(argument, at: (index, shader.arguments.count), bounds: bounds, environment: environment,
                        encoder: encoder)
            }
        } catch {
            encoder.endEncoding()
            throw error
        }
        let threadWidth = min(16, pipeline.threadExecutionWidth)
        let threadHeight = min(8, pipeline.maxTotalThreadsPerThreadgroup / threadWidth)
        encoder.dispatchThreads(
            MTLSize(width: columns, height: rows, depth: 1),
            threadsPerThreadgroup: MTLSize(width: threadWidth, height: threadHeight, depth: 1))
        encoder.endEncoding()
        command.commit()
        command.waitUntilCompleted()
        guard command.status == .completed else { throw command.error ?? ShaderPipelineError.cannotRender }

        let stride = 4 * columns
        guard let context = bitmapContext(columns, rows), let destination = context.data else {
            throw ShaderPipelineError.cannotRender
        }
        result.getBytes(destination, bytesPerRow: stride, from: MTLRegionMake2D(0, 0, columns, rows), mipmapLevel: 0)
        guard let image = context.makeImage() else { throw ShaderPipelineError.cannotRender }
        return image
    }

    private func put(
        _ argument: Shader.Argument, at place: (index: Int, count: Int), bounds: CGRect,
        environment: EnvironmentValues, encoder: any MTLComputeCommandEncoder
    ) throws {
        let index = place.index
        func putBytes(_ bytes: UnsafeRawBufferPointer, emptyLength: Int = 4, at bufferIndex: Int) throws {
            let length = max(bytes.count, emptyLength)
            guard let buffer = device.makeBuffer(length: length, options: .storageModeShared) else {
                throw ShaderPipelineError.cannotRender
            }
            if let source = bytes.baseAddress, !bytes.isEmpty {
                buffer.contents().copyMemory(from: source, byteCount: bytes.count)
            }
            encoder.setBuffer(buffer, offset: 0, index: bufferIndex)
        }
        func putFloats(_ values: [Float], count: Int? = nil) throws {
            try values.withUnsafeBytes { try putBytes($0, at: index + 2) }
            if let count {
                var count = Int32(clamping: count)
                encoder.setBytes(&count, length: MemoryLayout<Int32>.size, index: place.count + index + 2)
            }
        }
        func rgba(_ color: Color) -> [Float] {
            let resolved = color.resolve(in: environment)
            let alpha = resolved.opacity
            return [resolved.red * alpha, resolved.green * alpha, resolved.blue * alpha, alpha]
        }

        switch argument.value {
        case let .floats(values): try putFloats(values)
        case let .floatArray(values): try putFloats(values, count: values.count)
        case .bounds: try putFloats([Float(bounds.left), Float(bounds.top),
                                    Float(bounds.size.width), Float(bounds.size.height)])
        case let .color(color): try putFloats(rgba(color))
        case let .colorArray(colors):
            let bytes = colors.flatMap(rgba).map(shaderHalfBits)
            try bytes.withUnsafeBytes { try putBytes($0, emptyLength: 8, at: index + 2) }
            var count = Int32(clamping: colors.count)
            encoder.setBytes(&count, length: MemoryLayout<Int32>.size, index: place.count + index + 2)
        case let .data(data):
            try data.withUnsafeBytes { try putBytes($0, at: index + 2) }
            var count = Int32(clamping: data.count)
            encoder.setBytes(&count, length: MemoryLayout<Int32>.size, index: place.count + index + 2)
        case let .image(image):
            let pixels = onMain { image.resolved(environment)?.cgImage }
            let texture = try texture(pixels?.width ?? 1, pixels?.height ?? 1, image: pixels)
            encoder.setTexture(texture, index: index + 2)
        }
    }

    private func texture(_ width: Int, _ height: Int, image: CGImage?) throws -> any MTLTexture {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .rgba8Unorm, width: width, height: height, mipmapped: false)
        descriptor.storageMode = .shared
        descriptor.usage = [.shaderRead, .shaderWrite]
        guard let texture = device.makeTexture(descriptor: descriptor) else { throw ShaderPipelineError.cannotRender }
        if let image {
            guard let context = bitmapContext(width, height), let pixels = context.data else {
                throw ShaderPipelineError.cannotRender
            }
            context.draw(image, in: CGRect(0, 0, CGFloat(width), CGFloat(height)))
            texture.replace(region: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0,
                            withBytes: pixels, bytesPerRow: width * 4)
        }
        return texture
    }
}

private func bitmapContext(_ width: Int, _ height: Int) -> CGContext? {
    return CGContext(
        data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
        space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
}

private func shaderHalfBits(_ value: Float) -> UInt16 {
    return Float16(value).bitPattern
}
