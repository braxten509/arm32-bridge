// Describes how one video track is placed over time: its transform, opacity and crop.
//
// Used by games that join or animate videos.
// Uses the mutable layer instruction to hold the ramps.
//
// Main parts, in order: the three ramp types, reading ramps, the configuration, and Core Animation layers.

@_exported import AVFoundation
import Foundation
import QuartzCore

private protocol LayerReplacing {}

extension LayerReplacing {
    init(replacement: Self) { self = replacement }
}

extension AVVideoCompositionLayerInstruction: LayerReplacing {}
extension AVVideoCompositionCoreAnimationTool: LayerReplacing {}

extension AVVideoCompositionLayerInstruction {
    public struct CropRectangleRamp: Equatable, Sendable {
        public var timeRange: CMTimeRange
        public var start: CGRect
        public var end: CGRect

        public init(timeRange: CMTimeRange, start: CGRect, end: CGRect) {
            self.timeRange = timeRange
            self.start = start
            self.end = end
        }
    }

    public struct OpacityRamp: Equatable, Sendable {
        public var timeRange: CMTimeRange
        public var start: Float
        public var end: Float

        public init(timeRange: CMTimeRange, start: Float, end: Float) {
            self.timeRange = timeRange
            self.start = start
            self.end = end
        }
    }

    public struct TransformRamp: Equatable, Sendable {
        public var timeRange: CMTimeRange
        public var start: CGAffineTransform
        public var end: CGAffineTransform

        public init(timeRange: CMTimeRange, start: CGAffineTransform, end: CGAffineTransform) {
            self.timeRange = timeRange
            self.start = start
            self.end = end
        }
    }

    public func cropRectangleRamp(at time: CMTime) -> AVVideoCompositionLayerInstruction.CropRectangleRamp? {
        var start = CGRect.zero
        var end = CGRect.zero
        var range = CMTimeRange.zero
        guard getCropRectangleRamp(for: time, startCropRectangle: &start, endCropRectangle: &end, timeRange: &range)
        else { return nil }
        return CropRectangleRamp(timeRange: range, start: start, end: end)
    }

    public func opacityRamp(at time: CMTime) -> AVVideoCompositionLayerInstruction.OpacityRamp? {
        var start: Float = 0
        var end: Float = 0
        var range = CMTimeRange.zero
        guard getOpacityRamp(for: time, startOpacity: &start, endOpacity: &end, timeRange: &range) else { return nil }
        return OpacityRamp(timeRange: range, start: start, end: end)
    }

    public func transformRamp(at time: CMTime) -> AVVideoCompositionLayerInstruction.TransformRamp? {
        var start = CGAffineTransform.identity
        var end = CGAffineTransform.identity
        var range = CMTimeRange.zero
        guard getTransformRamp(for: time, start: &start, end: &end, timeRange: &range) else { return nil }
        return TransformRamp(timeRange: range, start: start, end: end)
    }

    public struct Configuration: @unchecked Sendable {
        public var trackID: CMPersistentTrackID {
            get { layer.trackID }
            set {
                detach()
                layer.trackID = newValue
            }
        }

        private var layer: AVMutableVideoCompositionLayerInstruction

        public init(trackID: CMPersistentTrackID = .zero) {
            layer = AVMutableVideoCompositionLayerInstruction()
            layer.trackID = trackID
        }

        public init(assetTrack: AVAssetTrack) {
            layer = AVMutableVideoCompositionLayerInstruction(assetTrack: assetTrack)
        }

        /// Gives this value its own copy before a change, as other values may share it.
        private mutating func detach() {
            if !isKnownUniquelyReferenced(&layer) {
                layer = layer.mutableCopy() as! AVMutableVideoCompositionLayerInstruction
            }
        }

        public func cropRectangleRamp(at time: CMTime) -> AVVideoCompositionLayerInstruction.CropRectangleRamp? {
            layer.cropRectangleRamp(at: time)
        }

        public func opacityRamp(at time: CMTime) -> AVVideoCompositionLayerInstruction.OpacityRamp? {
            layer.opacityRamp(at: time)
        }

        public func transformRamp(at time: CMTime) -> AVVideoCompositionLayerInstruction.TransformRamp? {
            layer.transformRamp(at: time)
        }

        public mutating func setOpacity(_ opacity: Float, at time: CMTime) {
            detach()
            layer.setOpacity(opacity, at: time)
        }

        public mutating func addOpacityRamp(_ ramp: AVVideoCompositionLayerInstruction.OpacityRamp) {
            detach()
            layer.setOpacityRamp(fromStartOpacity: ramp.start, toEndOpacity: ramp.end, timeRange: ramp.timeRange)
        }

        public mutating func setTransform(_ transform: CGAffineTransform, at time: CMTime) {
            detach()
            layer.setTransform(transform, at: time)
        }

        public mutating func addTransformRamp(_ ramp: AVVideoCompositionLayerInstruction.TransformRamp) {
            detach()
            layer.setTransformRamp(fromStart: ramp.start, toEnd: ramp.end, timeRange: ramp.timeRange)
        }

        public mutating func setCropRectangle(_ rect: CGRect, at time: CMTime) {
            detach()
            layer.setCropRectangle(rect, at: time)
        }

        public mutating func addCropRectangleRamp(_ ramp: AVVideoCompositionLayerInstruction.CropRectangleRamp) {
            detach()
            layer.setCropRectangleRamp(
                fromStartCropRectangle: ramp.start, toEndCropRectangle: ramp.end, timeRange: ramp.timeRange)
        }

        fileprivate var made: AVMutableVideoCompositionLayerInstruction {
            layer.mutableCopy() as! AVMutableVideoCompositionLayerInstruction
        }
    }

    public convenience init(configuration: AVVideoCompositionLayerInstruction.Configuration) {
        self.init(replacement: configuration.made as! Self)
    }
}

extension AVVideoCompositionCoreAnimationTool {
    public struct Configuration {
        public var layers: [CALayer]
        public var containingLayer: CALayer

        public init(postProcessingAsVideoLayers layers: [CALayer], containingLayer: CALayer) {
            self.layers = layers
            self.containingLayer = containingLayer
        }

        public init(postProcessingAsVideoLayer layer: CALayer, containingLayer: CALayer) {
            self.layers = [layer]
            self.containingLayer = containingLayer
        }
    }

    public convenience init(configuration: sending AVVideoCompositionCoreAnimationTool.Configuration) {
        let tool = AVVideoCompositionCoreAnimationTool(
            postProcessingAsVideoLayers: configuration.layers, in: configuration.containingLayer)
        self.init(replacement: tool as! Self)
    }
}
