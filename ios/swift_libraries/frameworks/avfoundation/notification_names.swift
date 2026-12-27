// The old spellings of the player's and camera's notification names, and audio and video sendability.
//
// Used by games that observe playback and capture events.
// Uses the names the classes themselves post.
//
// Main parts, in order: player names, capture names, sendable classes, and observable classes.

@_exported import AVFoundation
import Foundation
import Observation

extension NSNotification.Name {
    @_alwaysEmitIntoClient public static var AVPlayerItemTimeJumped: NSNotification.Name {
        Self("AVPlayerItemTimeJumpedNotification")
    }
    @_alwaysEmitIntoClient public static var AVPlayerItemPlaybackStalled: NSNotification.Name {
        Self("AVPlayerItemPlaybackStalledNotification")
    }
    @_alwaysEmitIntoClient public static var AVPlayerItemNewErrorLogEntry: NSNotification.Name {
        Self("AVPlayerItemNewErrorLogEntry")
    }
    @_alwaysEmitIntoClient public static var AVPlayerItemNewAccessLogEntry: NSNotification.Name {
        Self("AVPlayerItemNewAccessLogEntry")
    }
    @_alwaysEmitIntoClient public static var AVPlayerItemDidPlayToEndTime: NSNotification.Name {
        Self("AVPlayerItemDidPlayToEndTimeNotification")
    }
    @_alwaysEmitIntoClient public static var AVPlayerItemFailedToPlayToEndTime: NSNotification.Name {
        Self("AVPlayerItemFailedToPlayToEndTimeNotification")
    }
    @_alwaysEmitIntoClient public static var AVPlayerInterstitialEventMonitorAssetListResponseStatusDidChange:
        NSNotification.Name
    {
        Self("AVPlayerInterstitialEventMonitorAssetListResponseStatusDidChange")
    }
    @_alwaysEmitIntoClient public static var AVCaptureSessionRuntimeError: NSNotification.Name {
        AVCaptureSession.runtimeErrorNotification
    }
    @_alwaysEmitIntoClient public static var AVCaptureSessionDidStartRunning: NSNotification.Name {
        AVCaptureSession.didStartRunningNotification
    }
    @_alwaysEmitIntoClient public static var AVCaptureSessionDidStopRunning: NSNotification.Name {
        AVCaptureSession.didStopRunningNotification
    }
    @_alwaysEmitIntoClient public static var AVCaptureSessionWasInterrupted: NSNotification.Name {
        AVCaptureSession.wasInterruptedNotification
    }
    @_alwaysEmitIntoClient public static var AVCaptureSessionInterruptionEnded: NSNotification.Name {
        AVCaptureSession.interruptionEndedNotification
    }
    @_alwaysEmitIntoClient public static var AVCaptureInputPortFormatDescriptionDidChange: NSNotification.Name {
        AVCaptureInput.Port.formatDescriptionDidChangeNotification
    }
    @_alwaysEmitIntoClient public static var AVCaptureDeviceWasConnected: NSNotification.Name {
        AVCaptureDevice.wasConnectedNotification
    }
    @_alwaysEmitIntoClient public static var AVCaptureDeviceWasDisconnected: NSNotification.Name {
        AVCaptureDevice.wasDisconnectedNotification
    }
    @_alwaysEmitIntoClient public static var AVCaptureDeviceSubjectAreaDidChange: NSNotification.Name {
        AVCaptureDevice.subjectAreaDidChangeNotification
    }
}

extension AVAssetResourceLoader: @unchecked Sendable {}
extension AVAssetResourceLoadingRequest: @unchecked Sendable {}
extension AVAssetResourceLoadingRequestor: @unchecked Sendable {}
extension AVAssetResourceRenewalRequest: @unchecked Sendable {}
extension AVAssetResourceLoadingContentInformationRequest: @unchecked Sendable {}
extension AVAssetResourceLoadingDataRequest: @unchecked Sendable {}
extension AVRouteDetector: @unchecked Sendable {}
extension AVVideoComposition: @unchecked Sendable {}
extension AVAssetVariant.VideoAttributes: @unchecked Sendable {}
extension AVAssetDownloadStorageManager: @unchecked Sendable {}
extension AVCoordinatedPlaybackSuspension: @unchecked Sendable {}
extension AVPlaybackCoordinator: @unchecked Sendable {}
extension AVCaptionGroup: @unchecked Sendable {}

extension AVPlayer: Observable {}
extension AVPlayerItem: Observable {}
extension AVPlayerItemTrack: Observable {}
extension AVCaptureSmartFramingMonitor: Observable {}
