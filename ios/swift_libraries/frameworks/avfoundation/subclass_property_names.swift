// The typed names of the properties of special kinds of assets.
//
// Used by games that load these properties with `load`.
// Uses each object's own property to read a loaded value.
//
// Main parts, in order: each kind of asset.

@_exported import AVFoundation
import Foundation

extension AVPartialAsyncProperty where Root: AVURLAsset {
    public static var variants: AVAsyncProperty<Root, [AVAssetVariant]> {
        AVAsyncProperty("variants") { ($0 as? AVURLAsset)?.variants }
    }
}

extension AVPartialAsyncProperty where Root: AVURLAsset {
    public static var tracks: AVAsyncProperty<Root, [AVAssetTrack]> {
        AVAsyncProperty("tracks") { ($0 as? AVURLAsset)?.tracks }
    }
}

extension AVPartialAsyncProperty where Root: AVMutableMovie {
    public static var tracks: AVAsyncProperty<Root, [AVMutableMovieTrack]> {
        AVAsyncProperty("tracks") { ($0 as? AVMutableMovie)?.tracks }
    }
}

extension AVPartialAsyncProperty where Root: AVMovie {
    public static var tracks: AVAsyncProperty<Root, [AVMovieTrack]> {
        AVAsyncProperty("tracks") { ($0 as? AVMovie)?.tracks }
    }
}

extension AVPartialAsyncProperty where Root: AVFragmentedMovie {
    public static var tracks: AVAsyncProperty<Root, [AVFragmentedMovieTrack]> {
        AVAsyncProperty("tracks") { ($0 as? AVFragmentedMovie)?.tracks }
    }
}

extension AVPartialAsyncProperty where Root: AVFragmentedAsset {
    public static var tracks: AVAsyncProperty<Root, [AVFragmentedAssetTrack]> {
        AVAsyncProperty("tracks") { ($0 as? AVFragmentedAsset)?.tracks }
    }
}

extension AVPartialAsyncProperty where Root: AVComposition {
    public static var tracks: AVAsyncProperty<Root, [AVCompositionTrack]> {
        AVAsyncProperty("tracks") { ($0 as? AVComposition)?.tracks }
    }
}

extension AVPartialAsyncProperty where Root: AVMutableComposition {
    public static var tracks: AVAsyncProperty<Root, [AVMutableCompositionTrack]> {
        AVAsyncProperty("tracks") { ($0 as? AVMutableComposition)?.tracks }
    }
}
