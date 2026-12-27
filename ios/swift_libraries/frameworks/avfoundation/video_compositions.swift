// Builds video compositions from value descriptions: instructions, layer ramps, layers and filters.
//
// Used by games that edit or filter videos.
// Uses the mutable composition classes to hold the values.
//
// Main parts, in order: filtering, composition options, instructions, layer instructions, and layers.

@_exported import AVFoundation
import Foundation
import CoreImage
import QuartzCore

// Lets an initializer hand back the mutable object that holds the described values.
private protocol CompositionReplacing {}

extension CompositionReplacing {
    init(replacement: Self) { self = replacement }
}

extension AVVideoComposition: CompositionReplacing {}
extension AVVideoCompositionInstruction: CompositionReplacing {}

public struct AVCIImageFilteringParameters {
    public let sourceImage: CIImage
    public let compositionTime: CMTime
    public let renderSize: CGSize
}

public struct AVCIImageFilteringResult {
    public let resultImage: CIImage
    public let ciContext: CIContext?

    public init(resultImage: CIImage, ciContext: CIContext? = nil) {
        self.resultImage = resultImage
        self.ciContext = ciContext
    }
}

private struct FilteringRequest: @unchecked Sendable {
    let request: AVAsynchronousCIImageFilteringRequest

    var parameters: AVCIImageFilteringParameters {
        AVCIImageFilteringParameters(
            sourceImage: request.sourceImage, compositionTime: request.compositionTime,
            renderSize: request.renderSize)
    }
}

extension AVVideoComposition {
    public nonisolated(nonsending) convenience init(
        applyingFiltersTo asset: AVAsset,
        applier: @escaping @Sendable (AVCIImageFilteringParameters) async throws -> AVCIImageFilteringResult
    ) async throws {
        _ = try await asset.load(.tracks, .duration)
        self.init(asset: asset) { request in
            let pending = FilteringRequest(request: request)
            Task {
                do {
                    let result = try await applier(pending.parameters)
                    pending.request.finish(with: result.resultImage, context: result.ciContext)
                } catch {
                    pending.request.finish(with: error)
                }
            }
        }
    }

    public struct Configuration: @unchecked Sendable {
        public var animationTool: AVVideoCompositionCoreAnimationTool?
        public var colorPrimaries: String?
        public var colorTransferFunction: String?
        public var colorYCbCrMatrix: String?
        public var customVideoCompositorClass: (any AVVideoCompositing.Type)?
        public var frameDuration: CMTime
        public var instructions: [any AVVideoCompositionInstructionProtocol]
        public var outputBufferDescription: [[CMTag]]?
        public var spatialVideoConfigurations: [AVSpatialVideoConfiguration]
        public var perFrameHDRDisplayMetadataPolicy: AVVideoComposition.PerFrameHDRDisplayMetadataPolicy
        public var renderScale: Float
        public var renderSize: CGSize
        public var sourceSampleDataTrackIDs: [CMPersistentTrackID]
        public var sourceTrackIDForFrameTiming: CMPersistentTrackID

        public nonisolated(nonsending) init(
            for asset: AVAsset, prototypeInstruction: AVVideoCompositionInstruction? = nil
        ) async throws {
            _ = try await asset.load(.tracks, .duration)
            let made = AVMutableVideoComposition(propertiesOf: asset)
            if let prototypeInstruction, let first = made.instructions.first {
                let copy = prototypeInstruction.mutableCopy() as! AVMutableVideoCompositionInstruction
                copy.timeRange = first.timeRange
                made.instructions = [copy] + made.instructions.dropFirst()
            }
            self.init(
                animationTool: made.animationTool, colorPrimaries: made.colorPrimaries,
                colorTransferFunction: made.colorTransferFunction, colorYCbCrMatrix: made.colorYCbCrMatrix,
                customVideoCompositorClass: made.customVideoCompositorClass, frameDuration: made.frameDuration,
                instructions: made.instructions, renderScale: made.renderScale, renderSize: made.renderSize,
                sourceTrackIDForFrameTiming: made.sourceTrackIDForFrameTiming)
        }

        public init(
            animationTool: AVVideoCompositionCoreAnimationTool? = nil, colorPrimaries: String? = nil,
            colorTransferFunction: String? = nil, colorYCbCrMatrix: String? = nil,
            customVideoCompositorClass: (any AVVideoCompositing.Type)? = nil, frameDuration: CMTime = CMTime.zero,
            instructions: [any AVVideoCompositionInstructionProtocol] = [any AVVideoCompositionInstructionProtocol](),
            outputBufferDescription: [[CMTag]]? = nil,
            perFrameHDRDisplayMetadataPolicy: AVVideoComposition.PerFrameHDRDisplayMetadataPolicy = .propagate,
            renderScale: Float = 1.0, renderSize: CGSize = .zero,
            sourceSampleDataTrackIDs: [CMPersistentTrackID] = [CMPersistentTrackID](),
            sourceTrackIDForFrameTiming: Int32 = CMPersistentTrackID.zero,
            spatialVideoConfigurations: [AVSpatialVideoConfiguration] = []
        ) {
            self.animationTool = animationTool
            self.colorPrimaries = colorPrimaries
            self.colorTransferFunction = colorTransferFunction
            self.colorYCbCrMatrix = colorYCbCrMatrix
            self.customVideoCompositorClass = customVideoCompositorClass
            self.frameDuration = frameDuration
            self.instructions = instructions
            self.outputBufferDescription = outputBufferDescription
            self.perFrameHDRDisplayMetadataPolicy = perFrameHDRDisplayMetadataPolicy
            self.renderScale = renderScale
            self.renderSize = renderSize
            self.sourceSampleDataTrackIDs = sourceSampleDataTrackIDs
            self.sourceTrackIDForFrameTiming = sourceTrackIDForFrameTiming
            self.spatialVideoConfigurations = spatialVideoConfigurations
        }
    }

    public convenience init(configuration: AVVideoComposition.Configuration) {
        let made = AVMutableVideoComposition()
        made.animationTool = configuration.animationTool
        made.colorPrimaries = configuration.colorPrimaries
        made.colorTransferFunction = configuration.colorTransferFunction
        made.colorYCbCrMatrix = configuration.colorYCbCrMatrix
        made.customVideoCompositorClass = configuration.customVideoCompositorClass
        made.frameDuration = configuration.frameDuration
        made.instructions = configuration.instructions
        made.perFrameHDRDisplayMetadataPolicy = configuration.perFrameHDRDisplayMetadataPolicy
        made.renderScale = configuration.renderScale
        made.renderSize = configuration.renderSize
        made.sourceTrackIDForFrameTiming = configuration.sourceTrackIDForFrameTiming
        let facts = CompositionFacts.of(made)
        facts.sampleDataTracks = configuration.sourceSampleDataTrackIDs
        facts.outputBuffers = configuration.outputBufferDescription
        facts.spatialConfigurations = configuration.spatialVideoConfigurations
        self.init(replacement: made as! Self)
    }
}

extension AVVideoCompositionInstruction {
    public struct Configuration: @unchecked Sendable {
        public var backgroundColor: CGColor?
        public var enablePostProcessing: Bool
        public var layerInstructions: [AVVideoCompositionLayerInstruction]
        public var requiredSourceSampleDataTrackIDs: [CMPersistentTrackID]
        public var timeRange: CMTimeRange

        public init(
            backgroundColor: CGColor? = nil, enablePostProcessing: Bool = true,
            layerInstructions: [AVVideoCompositionLayerInstruction] = [],
            requiredSourceSampleDataTrackIDs: [CMPersistentTrackID] = [], timeRange: CMTimeRange = .zero
        ) {
            self.backgroundColor = backgroundColor
            self.enablePostProcessing = enablePostProcessing
            self.layerInstructions = layerInstructions
            self.requiredSourceSampleDataTrackIDs = requiredSourceSampleDataTrackIDs
            self.timeRange = timeRange
        }
    }

    public convenience init(configuration: AVVideoCompositionInstruction.Configuration) {
        let made = AVMutableVideoCompositionInstruction()
        made.backgroundColor = configuration.backgroundColor
        made.enablePostProcessing = configuration.enablePostProcessing
        made.layerInstructions = configuration.layerInstructions
        made.timeRange = configuration.timeRange
        self.init(replacement: made as! Self)
    }
}
