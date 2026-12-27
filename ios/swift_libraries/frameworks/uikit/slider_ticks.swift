// Tick marks, a neutral point and an allowed range for sliders.
//
// Used by games that give a slider fixed steps.
// Uses UIKit's slider and hands the look of the track to the native side.
//
// Main parts, in order: the settings, the slider property, and keeping the value on a step.

import Foundation
import ObjectiveC

extension UISlider {
    public struct TrackConfiguration: Hashable {
        public struct Tick: Hashable {
            /// Where the tick sits, from 0 at the start of the track to 1 at its end.
            public let position: Float
            public var title: String?
            public var image: UIImage?

            public init(position: Float, title: String? = nil, image: UIImage? = nil) {
                self.position = position
                self.title = title
                self.image = image
            }
        }

        public var allowsTickValuesOnly: Bool
        public var neutralValue: Float
        public var enabledRange: ClosedRange<Float>
        public let ticks: [UISlider.TrackConfiguration.Tick]

        public init(
            allowsTickValuesOnly: Bool = true, neutralValue: Float = 0, enabledRange: ClosedRange<Float> = 0...1,
            ticks: [UISlider.TrackConfiguration.Tick]
        ) {
            self.allowsTickValuesOnly = allowsTickValuesOnly
            self.neutralValue = neutralValue
            self.enabledRange = enabledRange
            self.ticks = ticks.sorted { $0.position < $1.position }
        }

        public init(
            allowsTickValuesOnly: Bool = true, neutralValue: Float = 0, enabledRange: ClosedRange<Float> = 0...1,
            numberOfTicks: Int
        ) {
            let steps = Float(max(numberOfTicks - 1, 1))
            self.init(
                allowsTickValuesOnly: allowsTickValuesOnly, neutralValue: neutralValue, enabledRange: enabledRange,
                ticks: (0..<max(numberOfTicks, 0)).map { Tick(position: Float($0) / steps) }
            )
        }
    }
}

private nonisolated(unsafe) var trackConfigurationKey: UInt8 = 0

@objc private protocol TickTrackDrawer {
    @objc(_setTrackConfiguration:) optional func setTrack(_ description: NSDictionary?)
}

extension UISlider {
    @MainActor @preconcurrency public var trackConfiguration: UISlider.TrackConfiguration? {
        get { objc_getAssociatedObject(self, &trackConfigurationKey) as? TrackConfiguration }
        set {
            objc_setAssociatedObject(self, &trackConfigurationKey, newValue, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            let drawer = unsafeBitCast(self as AnyObject, to: TickTrackDrawer.self)
            drawer.setTrack?(newValue.map(describe))

            let identifier = UIAction.Identifier("UIKit.sliderTicks")
            removeAction(identifiedBy: identifier, for: .valueChanged)
            guard newValue != nil else { return }
            let keeper = UIAction(identifier: identifier) { [weak self] _ in self?.keepValueOnTrack() }
            addAction(keeper, for: .valueChanged)
            keepValueOnTrack()
        }
    }

    private func describe(_ track: TrackConfiguration) -> NSDictionary {
        let ticks: [[String: Any]] = track.ticks.map { tick in
            var entry: [String: Any] = ["position": tick.position]
            if let title = tick.title { entry["title"] = title }
            if let image = tick.image { entry["image"] = image }
            return entry
        }
        return [
            "ticksOnly": track.allowsTickValuesOnly,
            "neutral": track.neutralValue,
            "lowest": track.enabledRange.lowerBound,
            "highest": track.enabledRange.upperBound,
            "ticks": ticks,
        ] as NSDictionary
    }

    private func keepValueOnTrack() {
        guard let track = trackConfiguration else { return }
        let length = maximumValue - minimumValue
        guard length > 0 else { return }
        let range = track.enabledRange
        var place = Swift.min(Swift.max((value - minimumValue) / length, range.lowerBound), range.upperBound)
        if track.allowsTickValuesOnly {
            let reachable = track.ticks.map(\.position).filter { range.contains($0) }
            if let nearest = reachable.min(by: { abs($0 - place) < abs($1 - place) }) { place = nearest }
        }
        let kept = minimumValue + place * length
        if kept != value { value = kept }
    }
}
