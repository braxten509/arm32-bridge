// What the photo picker shows: filters, search text, shape and layout mode.
//
// Used by games that let the player pick a photo, and by the picker configuration.
// Uses the picker's Objective-C classes, found by name.
//
// Main parts, in order: the mode, filters, search text, and the aspect ratio.

@_exported import PhotosUI
import Foundation
import UIKit

public struct PHPickerMode: Equatable, Hashable, Sendable {
    let number: Int
    public static let `default` = PHPickerMode(number: 0)

    public static var compact: PHPickerMode {
        PHPickerMode(number: 1)
    }
}

@objc private protocol PickerFilterFactory {
    var imagesFilter: AnyObject { get }
    var videosFilter: AnyObject { get }
    var livePhotosFilter: AnyObject { get }
    var depthEffectPhotosFilter: AnyObject { get }
    var burstsFilter: AnyObject { get }
    var panoramasFilter: AnyObject { get }
    var screenshotsFilter: AnyObject { get }
    var screenRecordingsFilter: AnyObject { get }
    var slomoVideosFilter: AnyObject { get }
    var timelapseVideosFilter: AnyObject { get }
    var cinematicVideosFilter: AnyObject { get }
    var spatialMediaFilter: AnyObject { get }
    var landscapeAspectRatioFilter: AnyObject { get }
    var portraitAspectRatioFilter: AnyObject { get }
    @objc(playbackStyleFilter:) func playbackStyleFilter(_ style: Int) -> AnyObject
    @objc(anyFilterMatchingSubfilters:) func anyFilter(_ filters: NSArray) -> AnyObject
    @objc(allFilterMatchingSubfilters:) func allFilter(_ filters: NSArray) -> AnyObject
    @objc(notFilterOfSubfilter:) func notFilter(_ filter: AnyObject) -> AnyObject
}

public struct PHPickerFilter: Equatable, Hashable, @unchecked Sendable {
    enum Fixed: Hashable {
        case images, videos, livePhotos, depthEffectPhotos, bursts, panoramas, screenshots, screenRecordings
        case slomoVideos, timelapseVideos, cinematicVideos, spatialMedia, landscape, portrait
    }

    indirect enum Rule: Hashable {
        case fixed(Fixed)
        case playbackStyle(Int)
        case any([Rule])
        case all([Rule])
        case not(Rule)
    }

    let rule: Rule

    public static let images = PHPickerFilter(rule: .fixed(.images))
    public static let videos = PHPickerFilter(rule: .fixed(.videos))
    public static let livePhotos = PHPickerFilter(rule: .fixed(.livePhotos))
    public static let depthEffectPhotos = PHPickerFilter(rule: .fixed(.depthEffectPhotos))
    public static let bursts = PHPickerFilter(rule: .fixed(.bursts))
    public static let panoramas = PHPickerFilter(rule: .fixed(.panoramas))
    public static let screenshots = PHPickerFilter(rule: .fixed(.screenshots))
    public static let screenRecordings = PHPickerFilter(rule: .fixed(.screenRecordings))
    public static let slomoVideos = PHPickerFilter(rule: .fixed(.slomoVideos))
    public static let timelapseVideos = PHPickerFilter(rule: .fixed(.timelapseVideos))
    public static let cinematicVideos = PHPickerFilter(rule: .fixed(.cinematicVideos))
    public static let spatialMedia = PHPickerFilter(rule: .fixed(.spatialMedia))
    public static let landscapeAspectRatio = PHPickerFilter(rule: .fixed(.landscape))
    public static let portraitAspectRatio = PHPickerFilter(rule: .fixed(.portrait))

    public static func playbackStyle(_ playbackStyle: PHAsset.PlaybackStyle) -> PHPickerFilter {
        PHPickerFilter(rule: .playbackStyle(playbackStyle.rawValue))
    }

    public static func any(of subfilters: [PHPickerFilter]) -> PHPickerFilter {
        PHPickerFilter(rule: .any(subfilters.map(\.rule)))
    }

    public static func all(of subfilters: [PHPickerFilter]) -> PHPickerFilter {
        PHPickerFilter(rule: .all(subfilters.map(\.rule)))
    }

    public static func not(_ filter: PHPickerFilter) -> PHPickerFilter {
        PHPickerFilter(rule: .not(filter.rule))
    }

    func makeObject() -> AnyObject? {
        guard let kind = NSClassFromString("PHPickerFilter") else { return nil }
        return Self.build(rule, unsafeBitCast(kind as AnyObject, to: PickerFilterFactory.self))
    }

    private static func fixed(_ kind: Fixed, _ factory: PickerFilterFactory) -> AnyObject {
        switch kind {
        case .images: factory.imagesFilter
        case .videos: factory.videosFilter
        case .livePhotos: factory.livePhotosFilter
        case .depthEffectPhotos: factory.depthEffectPhotosFilter
        case .bursts: factory.burstsFilter
        case .panoramas: factory.panoramasFilter
        case .screenshots: factory.screenshotsFilter
        case .screenRecordings: factory.screenRecordingsFilter
        case .slomoVideos: factory.slomoVideosFilter
        case .timelapseVideos: factory.timelapseVideosFilter
        case .cinematicVideos: factory.cinematicVideosFilter
        case .spatialMedia: factory.spatialMediaFilter
        case .landscape: factory.landscapeAspectRatioFilter
        case .portrait: factory.portraitAspectRatioFilter
        }
    }

    private static func build(_ rule: Rule, _ factory: PickerFilterFactory) -> AnyObject {
        switch rule {
        case .fixed(let kind):
            return fixed(kind, factory)
        case .playbackStyle(let style):
            return factory.playbackStyleFilter(style)
        case .any(let rules):
            return factory.anyFilter(rules.map { build($0, factory) } as NSArray)
        case .all(let rules):
            return factory.allFilter(rules.map { build($0, factory) } as NSArray)
        case .not(let inner):
            return factory.notFilter(build(inner, factory))
        }
    }
}

public struct PHPickerSearchText: Equatable, Hashable, @unchecked Sendable {
    let text: String
    let suggestion: UIPhotoSearchSuggestion?
    public var prefersAutomaticFocus: Bool = false

    public init(_ string: String) {
        text = string
        suggestion = nil
    }

    public init(photoSearchSuggestion: UIPhotoSearchSuggestion) {
        text = ""
        suggestion = photoSearchSuggestion
    }
}

public struct PHPickerAspectRatio: Equatable, Hashable, @unchecked Sendable {
    /// The width over the height, or nothing for the device's own shape.
    let ratio: CGFloat?

    public static let device = PHPickerAspectRatio(ratio: nil)

    public init(_ aspectRatio: CGFloat) {
        ratio = aspectRatio
    }

    private init(ratio: CGFloat?) {
        self.ratio = ratio
    }
}
