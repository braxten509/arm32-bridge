// What programs say about the maps below a view, and the modifiers that say it.
//
// Used by programs; `map_screen.swift` reads the settings.
// Uses SwiftUI's environment and keyframes.
//
// Main parts, in order: the settings, the link to a shown map, and the modifiers.

import CoreLocation
import Foundation
import SwiftUI

struct MapSettings {
    var style: MapStyle = .standard
    var controls: AnyView?
    var controlVisibility: Visibility = .automatic
    var cameraChanged: ((MapCameraUpdateContext) -> Void)?
    var cameraFrequency: MapCameraUpdateFrequency = .onEnd
    /// A trigger, and what makes the length and the value of the animation from a starting camera.
    var keyframes: (trigger: AnyHashable, make: (MapCamera) -> (Double, (Double) -> MapCamera))?
}

/// The map a reader or a control speaks of.
@MainActor final class MapLink {
    weak var host: MapHost?

    static var scoped: [Namespace.ID: MapLink] = [:]
    static weak var latest: MapLink?
}

private struct MapSettingsKey: EnvironmentKey {
    static var defaultValue: MapSettings { return MapSettings() }
}

private struct MapLinkKey: EnvironmentKey {
    static var defaultValue: MapLink? { return nil }
}

extension EnvironmentValues {
    var mapSettings: MapSettings {
        get { return self[MapSettingsKey.self] }
        set { self[MapSettingsKey.self] = newValue }
    }

    var mapLink: MapLink? {
        get { return self[MapLinkKey.self] }
        set { self[MapLinkKey.self] = newValue }
    }
}

extension View {
    nonisolated private func mapSetting(_ change: @escaping (inout MapSettings) -> Void) -> some View {
        return transformEnvironment(\.mapSettings) { change(&$0) }
    }

    @MainActor @preconcurrency public func mapStyle(_ value: MapStyle) -> some View {
        return mapSetting { $0.style = value }
    }

    @MainActor @preconcurrency public func mapControls(@ViewBuilder _ content: () -> some View) -> some View {
        let controls = AnyView(content())
        return mapSetting { $0.controls = controls }
    }

    @MainActor @preconcurrency public func mapControlVisibility(_ visibility: Visibility) -> some View {
        return mapSetting { $0.controlVisibility = visibility }
    }

    @MainActor @preconcurrency public func onMapCameraChange(
        frequency: MapCameraUpdateFrequency = .onEnd, _ action: @escaping () -> Void
    ) -> some View {
        return onMapCameraChange(frequency: frequency) { (_: MapCameraUpdateContext) in action() }
    }

    @MainActor @preconcurrency public func onMapCameraChange(
        frequency: MapCameraUpdateFrequency = .onEnd, _ action: @escaping (MapCameraUpdateContext) -> Void
    ) -> some View {
        return mapSetting { settings in
            settings.cameraChanged = action
            settings.cameraFrequency = frequency
        }
    }

    @MainActor @preconcurrency public func mapCameraKeyframeAnimator(
        trigger: some Equatable,
        @KeyframesBuilder<MapCamera> keyframes: @escaping (MapCamera) -> some Keyframes<MapCamera>
    ) -> some View {
        return modifier(CameraKeyframes(trigger: trigger) { camera in
            let timeline = KeyframeTimeline(initialValue: camera) { keyframes(camera) }
            return (timeline.duration, { timeline.value(time: $0) })
        })
    }

    @MainActor @preconcurrency public func mapScope(_ scope: Namespace.ID) -> some View {
        return self
    }

    // The map shows no features of its own, so what is said of them is never needed.
    @MainActor @preconcurrency public func mapFeatureSelectionAccessory(
        _ style: MapItemDetailSelectionAccessoryStyle? = .automatic
    ) -> some View {
        return self
    }

    @MainActor @preconcurrency public func mapFeatureSelectionContent(
        @MapContentBuilder content: @escaping (MapFeature) -> some MapContent
    ) -> some View {
        return self
    }

    @MainActor @preconcurrency public func mapFeatureSelectionDisabled(
        _ selectionDisabled: @escaping (MapFeature) -> Bool
    ) -> some View {
        return self
    }
}

/// Counts the changes of a value that can only be compared, so the map can tell them.
private struct CameraKeyframes<Trigger: Equatable>: ViewModifier {
    let trigger: Trigger
    let make: (MapCamera) -> (Double, (Double) -> MapCamera)
    @State private var changes = 0

    func body(content: Content) -> some View {
        let number = changes
        return content
            .transformEnvironment(\.mapSettings) { $0.keyframes = (AnyHashable(number), make) }
            .onChange(of: trigger) { _, _ in changes += 1 }
    }
}
