// The typed names of the properties of tracks and metadata items.
//
// Used by games that load these properties with `load`.
// Uses each object's own property to read a loaded value.
//
// Main parts, in order: tracks and metadata items.

@_exported import AVFoundation
import Foundation

extension AVPartialAsyncProperty where Root: AVAssetTrack {
    public static var formatDescriptions: AVAsyncProperty<Root, [CMFormatDescription]> {
        AVAsyncProperty("formatDescriptions") {
            ($0 as? AVAssetTrack).map { $0.formatDescriptions.map { $0 as! CMFormatDescription } }
        }
    }
    public static var isPlayable: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("playable") { ($0 as? AVAssetTrack)?.isPlayable }
    }
    public static var isDecodable: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("decodable") { ($0 as? AVAssetTrack)?.isDecodable }
    }
    public static var isEnabled: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("enabled") { ($0 as? AVAssetTrack)?.isEnabled }
    }
    public static var isSelfContained: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("selfContained") { ($0 as? AVAssetTrack)?.isSelfContained }
    }
    public static var totalSampleDataLength: AVAsyncProperty<Root, Int64> {
        AVAsyncProperty("totalSampleDataLength") { ($0 as? AVAssetTrack)?.totalSampleDataLength }
    }
    public static var mediaCharacteristics: AVAsyncProperty<Root, [AVMediaCharacteristic]> {
        AVAsyncProperty("mediaCharacteristics") {
            ($0 as? NSObject)?.value(forKey: "mediaCharacteristics") as? [AVMediaCharacteristic]
        }
    }
    public static var timeRange: AVAsyncProperty<Root, CMTimeRange> {
        AVAsyncProperty("timeRange") { ($0 as? AVAssetTrack)?.timeRange }
    }
    public static var naturalTimeScale: AVAsyncProperty<Root, CMTimeScale> {
        AVAsyncProperty("naturalTimeScale") { ($0 as? AVAssetTrack)?.naturalTimeScale }
    }
    public static var estimatedDataRate: AVAsyncProperty<Root, Float> {
        AVAsyncProperty("estimatedDataRate") { ($0 as? AVAssetTrack)?.estimatedDataRate }
    }
    public static var languageCode: AVAsyncProperty<Root, String?> {
        AVAsyncProperty("languageCode") { ($0 as? AVAssetTrack)?.languageCode }
    }
    public static var extendedLanguageTag: AVAsyncProperty<Root, String?> {
        AVAsyncProperty("extendedLanguageTag") { ($0 as? AVAssetTrack)?.extendedLanguageTag }
    }
    public static var naturalSize: AVAsyncProperty<Root, CGSize> {
        AVAsyncProperty("naturalSize") { ($0 as? AVAssetTrack)?.naturalSize }
    }
    public static var preferredTransform: AVAsyncProperty<Root, CGAffineTransform> {
        AVAsyncProperty("preferredTransform") { ($0 as? AVAssetTrack)?.preferredTransform }
    }
    public static var preferredVolume: AVAsyncProperty<Root, Float> {
        AVAsyncProperty("preferredVolume") { ($0 as? AVAssetTrack)?.preferredVolume }
    }
    public static var hasAudioSampleDependencies: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("hasAudioSampleDependencies") { ($0 as? AVAssetTrack)?.hasAudioSampleDependencies }
    }
    public static var nominalFrameRate: AVAsyncProperty<Root, Float> {
        AVAsyncProperty("nominalFrameRate") { ($0 as? AVAssetTrack)?.nominalFrameRate }
    }
    public static var minFrameDuration: AVAsyncProperty<Root, CMTime> {
        AVAsyncProperty("minFrameDuration") { ($0 as? AVAssetTrack)?.minFrameDuration }
    }
    public static var requiresFrameReordering: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("requiresFrameReordering") { ($0 as? AVAssetTrack)?.requiresFrameReordering }
    }
    public static var segments: AVAsyncProperty<Root, [AVAssetTrackSegment]> {
        AVAsyncProperty("segments") { ($0 as? AVAssetTrack)?.segments }
    }
    public static var commonMetadata: AVAsyncProperty<Root, [AVMetadataItem]> {
        AVAsyncProperty("commonMetadata") { ($0 as? AVAssetTrack)?.commonMetadata }
    }
    public static var metadata: AVAsyncProperty<Root, [AVMetadataItem]> {
        AVAsyncProperty("metadata") { ($0 as? AVAssetTrack)?.metadata }
    }
    public static var availableMetadataFormats: AVAsyncProperty<Root, [AVMetadataFormat]> {
        AVAsyncProperty("availableMetadataFormats") { ($0 as? AVAssetTrack)?.availableMetadataFormats }
    }
    public static var availableTrackAssociationTypes: AVAsyncProperty<Root, [AVAssetTrack.AssociationType]> {
        AVAsyncProperty("availableTrackAssociationTypes") { ($0 as? AVAssetTrack)?.availableTrackAssociationTypes }
    }
    public static var canProvideSampleCursors: AVAsyncProperty<Root, Bool> {
        AVAsyncProperty("canProvideSampleCursors") { ($0 as? AVAssetTrack)?.canProvideSampleCursors }
    }
}

extension AVPartialAsyncProperty where Root: AVMetadataItem {
    public static var extraAttributes: AVAsyncProperty<Root, [AVMetadataExtraAttributeKey: Any]?> {
        AVAsyncProperty("extraAttributes") { ($0 as? AVMetadataItem)?.extraAttributes }
    }
    public static var value: AVAsyncProperty<Root, (any NSCopying & NSObjectProtocol)?> {
        AVAsyncProperty("value") { ($0 as? AVMetadataItem)?.value }
    }
    public static var stringValue: AVAsyncProperty<Root, String?> {
        AVAsyncProperty("stringValue") { ($0 as? AVMetadataItem)?.stringValue }
    }
    public static var numberValue: AVAsyncProperty<Root, NSNumber?> {
        AVAsyncProperty("numberValue") { ($0 as? AVMetadataItem)?.numberValue }
    }
    public static var dateValue: AVAsyncProperty<Root, Date?> {
        AVAsyncProperty("dateValue") { ($0 as? AVMetadataItem)?.dateValue }
    }
    public static var dataValue: AVAsyncProperty<Root, Data?> {
        AVAsyncProperty("dataValue") { ($0 as? AVMetadataItem)?.dataValue }
    }
}
