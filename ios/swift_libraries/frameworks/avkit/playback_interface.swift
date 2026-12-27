// The shapes a game's own player gives to the system's playback controls.
//
// Used by games that connect their own video player to AVKit's controls.
// Uses AVKit's playback interface types and CoreMedia times.
//
// Main parts, in order: what is playing, the protocols a player adopts.

import AVFoundation
import CoreMedia
import Foundation
import Observation
@_exported import AVKit

public struct AVPlaybackUserInterfaceContentMetadata: Sendable, Hashable {
    public struct VideoProperties: Sendable, Hashable {
        public var presentationSize: CGSize

        public init(presentationSize: CGSize) { self.presentationSize = presentationSize }

        public func hash(into hasher: inout Hasher) {
            hasher.combine(presentationSize.width)
            hasher.combine(presentationSize.height)
        }
    }

    public var videoProperties: VideoProperties?
    public var title: String?
    public var subtitle: String?
    public var artworkRepresentations: [AVPlaybackUserInterfaceContentArtwork]

    public init(
        videoProperties: VideoProperties? = nil, title: String? = nil, subtitle: String? = nil,
        artworkRepresentations: [AVPlaybackUserInterfaceContentArtwork] = []
    ) {
        self.videoProperties = videoProperties
        self.title = title
        self.subtitle = subtitle
        self.artworkRepresentations = artworkRepresentations
    }
}

@MainActor public protocol AVPlaybackUserInterfacePlaybackControllable: AnyObject, Observable {
    var isReady: Bool { get }
    var isPlaying: Bool { get set }
    var isBuffering: Bool { get }
    var playbackSpeed: Float { get set }
    var scanSpeed: Float { get set }
    var state: AVPlaybackUserInterfacePlaybackState { get set }
    var supportedSeekCapabilities: AVPlaybackUserInterfaceSeekCapabilities { get }
    var containsLiveStreamingContent: Bool { get }
    var error: (any Error)? { get }
}

@MainActor public protocol AVPlaybackUserInterfaceTimeControllable: AnyObject, Observable {
    var timeRange: CMTimeRange { get }
    var playbackPosition: AVPlaybackUserInterfacePlaybackPosition { get }
    func seek(to position: CMTime, tolerance: CMTime)
    var segments: [AVPlaybackUserInterfaceTimelineSegment] { get }
    var currentSegment: AVPlaybackUserInterfaceTimelineSegment { get }
    var seekableTimeRanges: [CMTimeRange]? { get }
}

@MainActor public protocol AVPlaybackUserInterfaceMediaSelectionControllable: AnyObject, Observable {
    var currentAudioOption: AVPlaybackUserInterfaceMediaSelectionOption? { get set }
    var currentAudioDescriptionOption: AVPlaybackUserInterfaceMediaSelectionOption? { get set }
    var currentLegibleOption: AVPlaybackUserInterfaceMediaSelectionOption? { get set }
    var audioOptions: [AVPlaybackUserInterfaceMediaSelectionOption] { get }
    var audioDescriptionOptions: [AVPlaybackUserInterfaceMediaSelectionOption] { get }
    var legibleOptions: [AVPlaybackUserInterfaceMediaSelectionOption] { get }
}

@MainActor public protocol AVPlaybackUserInterfaceVolumeControllable: AnyObject, Observable {
    var hasAudio: Bool { get }
    var isMuted: Bool { get set }
    var volume: Float { get set }
}

@MainActor public protocol AVPlaybackUserInterfaceMetadataProviding: AnyObject, Observable {
    var metadata: AVPlaybackUserInterfaceContentMetadata { get }
}

@MainActor public protocol AVPlaybackUserInterfaceControllable:
    AVPlaybackUserInterfaceMediaSelectionControllable, AVPlaybackUserInterfaceMetadataProviding,
    AVPlaybackUserInterfacePlaybackControllable, AVPlaybackUserInterfaceTimeControllable,
    AVPlaybackUserInterfaceVolumeControllable {}
