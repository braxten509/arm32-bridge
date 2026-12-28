// The map's buttons and marks, and `MapReader` with its sums between points and places.
//
// Used by programs that put controls on or beside a map.
// Uses the link to the shown map from `map_settings.swift`.
//
// Main parts, in order: finding the map, the controls, and the reader and its proxy.

import CoreLocation
import Foundation
import SwiftUI
import UIKit

/// The map a control with `scope` speaks of, else the one it lies on or the last one shown.
@MainActor private func host(_ scope: Namespace.ID?, _ link: MapLink?) -> MapHost? {
    if let scope, let scoped = MapLink.scoped[scope]?.host { return scoped }
    return link?.host ?? MapLink.latest?.host
}

private struct ControlButton<Label: View>: View {
    let action: () -> Void
    let label: Label

    init(action: @escaping () -> Void, @ViewBuilder label: () -> Label) {
        (self.action, self.label) = (action, label())
    }

    var body: some View {
        Button(action: action) {
            label
                .frame(width: 40, height: 40)
                .background { RoundedRectangle(cornerRadius: 10).fill(Color(uiColor: .systemBackground)) }
                .shadow(radius: 2)
        }
        .buttonStyle(.plain)
    }
}

/// The compass shows only when the map is turned, and this map keeps north up.
@MainActor @preconcurrency public struct MapCompass: View {
    @MainActor @preconcurrency public init(scope: Namespace.ID? = nil) {}

    @MainActor @preconcurrency public var body: some View { EmptyView() }
}

extension MapCompass: Sendable {}

@MainActor @preconcurrency public struct MapUserLocationButton: View {
    private let scope: Namespace.ID?
    @Environment(\.mapLink) private var link

    @MainActor @preconcurrency public init(scope: Namespace.ID? = nil) { self.scope = scope }

    @MainActor @preconcurrency public var body: some View {
        ControlButton {
            if let map = host(scope, link), let location = map.userLocation { map.center(on: location) }
        } label: {
            Image(systemName: "location")
        }
    }
}

extension MapUserLocationButton: Sendable {}

@MainActor @preconcurrency public struct MapLocationCompass: View {
    private let scope: Namespace.ID?

    @MainActor @preconcurrency public init(scope: Namespace.ID? = nil) { self.scope = scope }

    @MainActor @preconcurrency public var body: some View { MapUserLocationButton(scope: scope) }
}

extension MapLocationCompass: Sendable {}

/// This map is flat, so switching to a tilted view changes only the button.
@MainActor @preconcurrency public struct MapPitchToggle: View {
    @State private var isTilted = false

    @MainActor @preconcurrency public init(scope: Namespace.ID? = nil) {}

    @MainActor @preconcurrency public var body: some View {
        ControlButton {
            isTilted.toggle()
        } label: {
            Text(isTilted ? "2D" : "3D").font(.headline)
        }
    }
}

extension MapPitchToggle: Sendable {}

@MainActor @preconcurrency public struct MapPitchSlider: View {
    @MainActor @preconcurrency public init(scope: Namespace.ID? = nil) {}

    /// A flat map can't be tilted.
    @MainActor @preconcurrency public var body: some View { EmptyView() }
}

extension MapPitchSlider: Sendable {}

@MainActor @preconcurrency public struct MapZoomStepper: View {
    private let scope: Namespace.ID?
    @Environment(\.mapLink) private var link

    @MainActor @preconcurrency public init(scope: Namespace.ID? = nil) { self.scope = scope }

    @MainActor @preconcurrency public var body: some View {
        VStack(spacing: 1) {
            ControlButton { host(scope, link)?.zoom(by: 2) } label: { Image(systemName: "plus") }
            ControlButton { host(scope, link)?.zoom(by: 0.5) } label: { Image(systemName: "minus") }
        }
    }
}

extension MapZoomStepper: Sendable {}

@MainActor @preconcurrency public struct MapScaleView: View {
    private let scope: Namespace.ID?
    @Environment(\.mapLink) private var link

    @_disfavoredOverload @MainActor @preconcurrency
    public init(anchorEdge: HorizontalEdge = .leading, scope: Namespace.ID? = nil) { self.scope = scope }

    @MainActor @preconcurrency
    public init(alignment: HorizontalAlignment = .leading, scope: Namespace.ID? = nil) { self.scope = scope }

    @MainActor @preconcurrency public var body: some View {
        let width: CGFloat = 80
        if let map = host(scope, link), map.bounds.width > 0 {
            let start = map.place(atPoint: CGPoint(x: map.bounds.midX - width / 2, y: map.bounds.midY))
            let end = map.place(atPoint: CGPoint(x: map.bounds.midX + width / 2, y: map.bounds.midY))
            let meters = MKMapPoint(start).distance(to: MKMapPoint(end))
            VStack(spacing: 2) {
                Text(Measurement(value: meters, unit: UnitLength.meters).formatted()).font(.caption2)
                Rectangle().frame(width: width, height: 2)
            }
        }
    }
}

extension MapScaleView: Sendable {}

// MARK: The reader

public struct MapProxy {
    let link: MapLink

    public func camera(framing region: MKCoordinateRegion) -> MapCamera {
        return framed(region)
    }

    public func camera(framing rect: MKMapRect) -> MapCamera {
        return framed(MKCoordinateRegion(rect))
    }

    public func camera(framing item: MKMapItem, allowPitch: Bool = true) -> MapCamera {
        return MapCamera(centerCoordinate: item.placemark.coordinate, distance: 1000)
    }

    public func convert(_ point: CGPoint, from space: some CoordinateSpaceProtocol) -> CLLocationCoordinate2D? {
        let space = space.coordinateSpace
        return MainActor.assumeIsolated { () -> CLLocationCoordinate2D? in
            guard let map = link.host, map.bounds.width > 0 else { return nil }
            var local = point
            if case .global = space { local = map.convert(point, from: nil) }
            return map.place(atPoint: local)
        }
    }

    public func convert(_ coordinate: CLLocationCoordinate2D, to space: some CoordinateSpaceProtocol) -> CGPoint? {
        let space = space.coordinateSpace
        return MainActor.assumeIsolated { () -> CGPoint? in
            guard let map = link.host, map.bounds.width > 0 else { return nil }
            let local = map.point(of: coordinate)
            if case .global = space { return map.convert(local, to: nil) }
            return local
        }
    }
}

private func framed(_ region: MKCoordinateRegion) -> MapCamera {
    return camera(seeing: region)
}

@MainActor @preconcurrency public struct MapReader<Content>: View where Content: View {
    private let content: (MapProxy) -> Content
    @State private var link = MapLink()

    @MainActor @preconcurrency public init(@ViewBuilder content: @escaping (MapProxy) -> Content) {
        self.content = content
    }

    @MainActor @preconcurrency public var body: some View {
        content(MapProxy(link: link)).environment(\.mapLink, link)
    }
}

extension MapReader: Sendable {}
