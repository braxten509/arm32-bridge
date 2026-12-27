// The typed names of the properties of assets.
//
// Used by games that load these properties with `load`.
// Uses each object's own property to read a loaded value.
//
// Main parts, in order: assets.

@_exported import AVFoundation
import Foundation

extension AVPartialAsyncProperty where Root: AVAsset {
    public static var duration: AVAsyncProperty<Root, CMTime> {
        AVAsyncProperty("duration") { ($0 as? AVAsset)?.duration }
    }
    public static var preferredRate: AVAsyncProperty<Root, Float> {
        AVAsyncProperty("preferredRate") { ($0 as? AVAsset)?.preferredRate }
    }
    public static var preferredVolume: AVAsyncProperty<Root, Float> {
        AVAsyncProperty("preferredVolume") { ($0 as? AVAsset)?.preferredVolume }
    }
    public static var preferredTransform: AVAsyncProperty<Root, CGAffineTransform> {
        AVAsyncProperty("preferredTransform") { ($0 as? AVAsset)?.preferredTransform }
    }
    public static var minimumTimeOffsetFromLive: AVAsyncProperty<Root, CMTime> {
        AVAsyncProperty("minimumTimeOffsetFromLive") { ($0 as? AVAsset)?.minimumTimeOffsetFromLive }
    }
    public static var providesPreciseDurationAndTiming: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("providesPreciseDurationAndTiming") { ($0 as? AVAsset)?.providesPreciseDurationAndTiming }
    }
    public static var tracks: AVAsyncProperty<Root, [AVAssetTrack]> {
        AVAsyncProperty("tracks") { ($0 as? AVAsset)?.tracks }
    }
    public static var trackGroups: AVAsyncProperty<Root, [AVAssetTrackGroup]> {
        AVAsyncProperty("trackGroups") { ($0 as? AVAsset)?.trackGroups }
    }
    public static var creationDate: AVAsyncProperty<Root, AVMetadataItem?> {
        AVAsyncProperty("creationDate") { ($0 as? AVAsset)?.creationDate }
    }
    public static var lyrics: AVAsyncProperty<Root, String?> {
        AVAsyncProperty("lyrics") { ($0 as? AVAsset)?.lyrics }
    }
    public static var commonMetadata: AVAsyncProperty<Root, [AVMetadataItem]> {
        AVAsyncProperty("commonMetadata") { ($0 as? AVAsset)?.commonMetadata }
    }
    public static var metadata: AVAsyncProperty<Root, [AVMetadataItem]> {
        AVAsyncProperty("metadata") { ($0 as? AVAsset)?.metadata }
    }
    public static var availableMetadataFormats: AVAsyncProperty<Root, [AVMetadataFormat]> {
        AVAsyncProperty("availableMetadataFormats") { ($0 as? AVAsset)?.availableMetadataFormats }
    }
    public static var availableChapterLocales: AVAsyncProperty<Root, [Locale]> {
        AVAsyncProperty("availableChapterLocales") { ($0 as? AVAsset)?.availableChapterLocales }
    }
    public static var availableMediaCharacteristicsWithMediaSelectionOptions:
        AVAsyncProperty<Root, [AVMediaCharacteristic]>
    {
        AVAsyncProperty("availableMediaCharacteristicsWithMediaSelectionOptions") {
            ($0 as? AVAsset)?.availableMediaCharacteristicsWithMediaSelectionOptions
        }
    }
    public static var preferredMediaSelection: AVAsyncProperty<Root, AVMediaSelection> {
        AVAsyncProperty("preferredMediaSelection") { ($0 as? AVAsset)?.preferredMediaSelection }
    }
    public static var allMediaSelections: AVAsyncProperty<Root, [AVMediaSelection]> {
        AVAsyncProperty("allMediaSelections") { ($0 as? AVAsset)?.allMediaSelections }
    }
    public static var hasProtectedContent: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("hasProtectedContent") { ($0 as? AVAsset)?.hasProtectedContent }
    }
    public static var canContainFragments: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("canContainFragments") { ($0 as? AVAsset)?.canContainFragments }
    }
    public static var containsFragments: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("containsFragments") { ($0 as? AVAsset)?.containsFragments }
    }
    public static var overallDurationHint: AVAsyncProperty<Root, CMTime> {
        AVAsyncProperty("overallDurationHint") { ($0 as? AVAsset)?.overallDurationHint }
    }
    public static var isPlayable: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("playable") { ($0 as? AVAsset)?.isPlayable }
    }
    public static var isExportable: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("exportable") { ($0 as? AVAsset)?.isExportable }
    }
    public static var isReadable: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("readable") { ($0 as? AVAsset)?.isReadable }
    }
    public static var isComposable: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("composable") { ($0 as? AVAsset)?.isComposable }
    }
    public static var isCompatibleWithSavedPhotosAlbum: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("compatibleWithSavedPhotosAlbum") { ($0 as? AVAsset)?.isCompatibleWithSavedPhotosAlbum }
    }
    public static var isCompatibleWithAirPlayVideo: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("compatibleWithAirPlayVideo") { ($0 as? AVAsset)?.isCompatibleWithAirPlayVideo }
    }
}
