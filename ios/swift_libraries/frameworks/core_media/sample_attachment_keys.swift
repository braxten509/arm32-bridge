// The typed keys of the attachments a whole sample buffer can carry.
//
// Used by ready sample buffers.
// Uses the attachment key types of CoreVideo and the key names of CoreMedia.
//
// Main parts, in order: flags, trimming and speed, dropped frames, camera facts and notes.

import CoreVideo
import Foundation
@_exported import CoreMedia

public enum CMSampleBufferAttachmentKeyDefinitions: CVAttachmentKeyDefinitions {
    public typealias Flag = CVAttachmentKeyDefinitionWithDefault<CVAttachmentModePreferenceShouldPropagate, Bool>

    private static func name(_ key: CMSampleBuffer.AttachmentKey) -> CFString { key.rawValue }

    private static func flag(_ key: CMSampleBuffer.AttachmentKey) -> Flag {
        Flag(key.rawValue, defaultValue: false)
    }

    public static let emptyMedia:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, Bool> =
            flag(.emptyMedia)
    public static let permanentEmptyMedia:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, Bool> =
            flag(.permanentEmptyMedia)
    public static let displayEmptyMediaImmediately:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, Bool> =
            flag(.displayEmptyMediaImmediately)
    public static let drainAfterDecoding:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, Bool> =
            flag(.drainAfterDecoding)
    public static let endsPreviousSampleDuration:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, Bool> =
            flag(.endsPreviousSampleDuration)
    public static let fillDiscontinuitiesWithSilence:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, Bool> =
            flag(.fillDiscontinuitiesWithSilence)
    public static let forceKeyFrame:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, Bool> =
            flag(.forceKeyFrame)
    public static let resetDecoderBeforeDecoding:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, Bool> =
            flag(.resetDecoderBeforeDecoding)
    public static let resumeOutput:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, Bool> =
            flag(.resumeOutput)
    public static let reverse:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, Bool> =
            flag(.reverse)

    public static let speedMultiplier:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, Float> =
            CVAttachmentKeyDefinitionWithDefault(name(.speedMultiplier), defaultValue: 1)
    public static let trimDurationAtEnd:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, CMTime> =
            CVAttachmentKeyDefinitionWithDefault(name(.trimDurationAtEnd), defaultValue: .zero)
    public static let trimDurationAtStart:
        CVAttachmentKeyDefinitionWithDefault<CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, CMTime> =
            CVAttachmentKeyDefinitionWithDefault(name(.trimDurationAtStart), defaultValue: .zero)

    public static let droppedFrameReason: CVAttachmentKeyDefinition<
        CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, CMDroppedFrameReason
    > = CVAttachmentKeyDefinition(name(.droppedFrameReason))
    public static let droppedFrameReasonInfo: CVAttachmentKeyDefinition<
        CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, CMDroppedFrameReason.Info
    > = CVAttachmentKeyDefinition(name(.droppedFrameReasonInfo))
    public static let cameraIntrinsicMatrix: CVAttachmentKeyDefinition<
        CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, CMCameraIntrinsicMatrix
    > = CVAttachmentKeyDefinition(name(.cameraIntrinsicMatrix))
    public static let gradualDecoderRefresh: CVAttachmentKeyDefinition<
        CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, Int16
    > = CVAttachmentKeyDefinition(name(.gradualDecoderRefresh))
    public static let postNotificationWhenConsumed: CVAttachmentKeyDefinition<
        CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, CMCustomNotificationInfo
    > = CVAttachmentKeyDefinition(name(.postNotificationWhenConsumed))
    public static let stillImageLensStabilizationInfo: CVAttachmentKeyDefinition<
        CMSampleBufferAttachmentKeyDefinitions.ShouldPropagate, CMStillImageLensStabilization
    > = CVAttachmentKeyDefinition(name(.stillImageLensStabilizationInfo))
    public static let transitionID: CVAttachmentKeyDefinition<
        CMSampleBufferAttachmentKeyDefinitions.ShouldNotPropagate, Int
    > = CVAttachmentKeyDefinition(name(.transitionID))
}
