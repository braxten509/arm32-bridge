// Adds Swift forms to the Metal 4 compiler and archive: throwing calls and async calls.
//
// Used by games that build Metal 4 pipelines.
// Uses the compiler's Objective-C selectors.
//
// Main parts, in order: the selectors, result handling, the compiler, and the archive.

@_exported import Metal
import Foundation

private typealias Made = (AnyObject?, NSError?) -> Void
private typealias Failure = AutoreleasingUnsafeMutablePointer<NSError?>

@objc private protocol CompilerCalls: NSObjectProtocol {
    @objc(newComputePipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:error:)
    func computePipeline(
        _ descriptor: AnyObject, linking: AnyObject?, options: AnyObject?, error: Failure
    ) -> Unmanaged<AnyObject>?
    @objc(newComputePipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:completionHandler:)
    func computePipeline(
        _ descriptor: AnyObject, linking: AnyObject?, options: AnyObject?, completion: @escaping Made
    ) -> AnyObject?
    @objc(newRenderPipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:error:)
    func renderPipeline(
        _ descriptor: AnyObject, linking: AnyObject?, options: AnyObject?, error: Failure
    ) -> Unmanaged<AnyObject>?
    @objc(newRenderPipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:completionHandler:)
    func renderPipeline(
        _ descriptor: AnyObject, linking: AnyObject?, options: AnyObject?, completion: @escaping Made
    ) -> AnyObject?
    @objc(newRenderPipelineStateBySpecializationWithDescriptor:pipeline:error:)
    func specialized(_ descriptor: AnyObject, pipeline: AnyObject, error: Failure) -> Unmanaged<AnyObject>?
    @objc(newRenderPipelineStateBySpecializationWithDescriptor:pipeline:completionHandler:)
    func specialized(_ descriptor: AnyObject, pipeline: AnyObject, completion: @escaping Made) -> AnyObject?
    @objc(newBinaryFunctionWithDescriptor:compilerTaskOptions:error:)
    func binaryFunction(_ descriptor: AnyObject, options: AnyObject?, error: Failure) -> Unmanaged<AnyObject>?
    @objc(newBinaryFunctionWithDescriptor:compilerTaskOptions:completionHandler:)
    func binaryFunction(_ descriptor: AnyObject, options: AnyObject?, completion: @escaping Made) -> AnyObject?
    @objc(newLibraryWithDescriptor:completionHandler:)
    func library(_ descriptor: AnyObject, completion: @escaping Made) -> AnyObject?
    @objc(newDynamicLibrary:completionHandler:)
    func dynamicLibrary(_ library: AnyObject, completion: @escaping Made) -> AnyObject?
    @objc(newDynamicLibraryWithURL:completionHandler:)
    func dynamicLibrary(at url: NSURL, completion: @escaping Made) -> AnyObject?
    @objc(newMachineLearningPipelineStateWithDescriptor:error:)
    func learningPipeline(_ descriptor: AnyObject, error: Failure) -> Unmanaged<AnyObject>?
    @objc(newComputePipelineStateWithDescriptor:dynamicLinkingDescriptor:error:)
    func archivedCompute(_ descriptor: AnyObject, linking: AnyObject?, error: Failure) -> Unmanaged<AnyObject>?
    @objc(newRenderPipelineStateWithDescriptor:dynamicLinkingDescriptor:error:)
    func archivedRender(_ descriptor: AnyObject, linking: AnyObject?, error: Failure) -> Unmanaged<AnyObject>?
}

private func compiler(_ object: AnyObject) -> any CompilerCalls {
    unsafeBitCast(object, to: (any CompilerCalls).self)
}

private func missingResult() -> NSError {
    NSError(
        domain: MTLLibraryErrorDomain, code: 1,
        userInfo: [NSLocalizedDescriptionKey: "Metal gave no result and no error."])
}

private func checked<Result>(_ make: (Failure) -> Unmanaged<AnyObject>?) throws -> Result {
    var error: NSError?
    let made = make(&error)
    guard let result = made?.takeRetainedValue() as? Result else { throw error ?? missingResult() }
    return result
}

private func awaited<Result>(_ start: (@escaping Made) -> Void) async throws -> Result {
    let object = try await withCheckedThrowingContinuation {
        (continuation: CheckedContinuation<ResultBox, any Error>) in
        start { value, error in
            if let value {
                continuation.resume(returning: ResultBox(value))
            } else {
                continuation.resume(throwing: error ?? missingResult())
            }
        }
    }
    guard let result = object.value as? Result else { throw missingResult() }
    return result
}

private struct ResultBox: @unchecked Sendable {
    let value: AnyObject
    init(_ value: AnyObject) { self.value = value }
}

extension MTL4Compiler {
    public func makeComputePipelineState(
        descriptor: MTL4ComputePipelineDescriptor,
        dynamicLinkingDescriptor: MTL4PipelineStageDynamicLinkingDescriptor? = nil,
        compilerTaskOptions: MTL4CompilerTaskOptions? = nil
    ) throws -> any MTLComputePipelineState {
        try checked {
            compiler(self).computePipeline(
                descriptor, linking: dynamicLinkingDescriptor, options: compilerTaskOptions, error: $0)
        }
    }

    public func makeComputePipelineState(
        descriptor: MTL4ComputePipelineDescriptor,
        dynamicLinkingDescriptor: MTL4PipelineStageDynamicLinkingDescriptor? = nil,
        compilerTaskOptions: MTL4CompilerTaskOptions? = nil
    ) async throws -> any MTLComputePipelineState {
        try await awaited {
            _ = compiler(self).computePipeline(
                descriptor, linking: dynamicLinkingDescriptor, options: compilerTaskOptions, completion: $0)
        }
    }

    public func makeRenderPipelineState(
        descriptor: MTL4PipelineDescriptor,
        dynamicLinkingDescriptor: MTL4RenderPipelineDynamicLinkingDescriptor? = nil,
        compilerTaskOptions: MTL4CompilerTaskOptions? = nil
    ) throws -> any MTLRenderPipelineState {
        try checked {
            compiler(self).renderPipeline(
                descriptor, linking: dynamicLinkingDescriptor, options: compilerTaskOptions, error: $0)
        }
    }

    public func makeRenderPipelineState(
        descriptor: MTL4PipelineDescriptor,
        dynamicLinkingDescriptor: MTL4RenderPipelineDynamicLinkingDescriptor? = nil,
        compilerTaskOptions: MTL4CompilerTaskOptions? = nil
    ) async throws -> any MTLRenderPipelineState {
        try await awaited {
            _ = compiler(self).renderPipeline(
                descriptor, linking: dynamicLinkingDescriptor, options: compilerTaskOptions, completion: $0)
        }
    }

    public func makeRenderPipelineStateBySpecialization(
        descriptor: MTL4PipelineDescriptor, pipeline: any MTLRenderPipelineState
    ) throws -> any MTLRenderPipelineState {
        try checked { compiler(self).specialized(descriptor, pipeline: pipeline as AnyObject, error: $0) }
    }

    public func makeRenderPipelineStateBySpecialization(
        descriptor: MTL4PipelineDescriptor, pipeline: any MTLRenderPipelineState
    ) async throws -> any MTLRenderPipelineState {
        try await awaited {
            _ = compiler(self).specialized(descriptor, pipeline: pipeline as AnyObject, completion: $0)
        }
    }

    public func makeBinaryFunction(
        descriptor: MTL4BinaryFunctionDescriptor, compilerTaskOptions: MTL4CompilerTaskOptions? = nil
    ) throws -> any MTL4BinaryFunction {
        try checked { compiler(self).binaryFunction(descriptor, options: compilerTaskOptions, error: $0) }
    }

    public func makeBinaryFunction(
        descriptor: MTL4BinaryFunctionDescriptor, compilerTaskOptions: MTL4CompilerTaskOptions? = nil
    ) async throws -> any MTL4BinaryFunction {
        try await awaited {
            _ = compiler(self).binaryFunction(descriptor, options: compilerTaskOptions, completion: $0)
        }
    }

    public func makeLibrary(descriptor: MTL4LibraryDescriptor) async throws -> any MTLLibrary {
        try await awaited { _ = compiler(self).library(descriptor, completion: $0) }
    }

    public func makeDynamicLibrary(library: any MTLLibrary) async throws -> any MTLDynamicLibrary {
        try await awaited { _ = compiler(self).dynamicLibrary(library as AnyObject, completion: $0) }
    }

    public func makeDynamicLibrary(url: URL) async throws -> any MTLDynamicLibrary {
        try await awaited { _ = compiler(self).dynamicLibrary(at: url as NSURL, completion: $0) }
    }

    public func makeMachineLearningPipelineState(
        descriptor: MTL4MachineLearningPipelineDescriptor
    ) throws -> any MTL4MachineLearningPipelineState {
        try checked { compiler(self).learningPipeline(descriptor, error: $0) }
    }

    public func makeMachineLearningPipelineState(
        descriptor: MTL4MachineLearningPipelineDescriptor
    ) async throws -> any MTL4MachineLearningPipelineState {
        try checked { compiler(self).learningPipeline(descriptor, error: $0) }
    }
}

extension MTL4Archive {
    public func makeComputePipelineState(
        descriptor: MTL4ComputePipelineDescriptor,
        dynamicLinkingDescriptor: MTL4PipelineStageDynamicLinkingDescriptor? = nil
    ) throws -> any MTLComputePipelineState {
        try checked {
            compiler(self).archivedCompute(descriptor, linking: dynamicLinkingDescriptor, error: $0)
        }
    }

    public func makeRenderPipelineState(
        descriptor: MTL4PipelineDescriptor,
        dynamicLinkingDescriptor: MTL4RenderPipelineDynamicLinkingDescriptor? = nil
    ) throws -> any MTLRenderPipelineState {
        try checked {
            compiler(self).archivedRender(descriptor, linking: dynamicLinkingDescriptor, error: $0)
        }
    }
}
