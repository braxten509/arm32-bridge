// Where a map looks: the camera, its bounds, a position, and what a change of it tells.
//
// Used by programs that move the map, and by `map_host.swift`, which turns a position into a region.
// Uses MapKit's regions and map rectangles.
//
// Main parts, in order: the camera, bounds, positions, changes, and turning positions into regions.

import CoreLocation
import Foundation
import SwiftUI

/// The camera looks down with this opening angle, so its height says how much it sees.
private let halfViewAngle = 15.0 * Double.pi / 180

public struct MapCamera: Equatable {
    public var centerCoordinate: CLLocationCoordinate2D
    public var distance: Double
    public var heading: Double
    public var pitch: Double

    public static func == (lhs: MapCamera, rhs: MapCamera) -> Bool {
        return lhs.centerCoordinate.latitude == rhs.centerCoordinate.latitude
            && lhs.centerCoordinate.longitude == rhs.centerCoordinate.longitude && lhs.distance == rhs.distance
            && lhs.heading == rhs.heading && lhs.pitch == rhs.pitch
    }

    public init(
        centerCoordinate: CLLocationCoordinate2D, distance: Double, heading: Double = 0, pitch: Double = 0
    ) {
        (self.centerCoordinate, self.distance, self.heading, self.pitch) = (centerCoordinate, distance, heading, pitch)
    }

    public init(_ camera: MKMapCamera) {
        self.init(
            centerCoordinate: camera.centerCoordinate, distance: camera.centerCoordinateDistance,
            heading: camera.heading, pitch: camera.pitch)
    }
}

/// The camera that sees `region` whole.
func camera(seeing region: MKCoordinateRegion) -> MapCamera {
    let height = max(region.span.latitudeDelta, 0.0001) * metersPerDegree
    return MapCamera(centerCoordinate: region.center, distance: height / (2 * tan(halfViewAngle)))
}

/// The region a camera sees.
func region(seenBy camera: MapCamera) -> MKCoordinateRegion {
    let height = 2 * camera.distance * tan(halfViewAngle)
    return MKCoordinateRegion(center: camera.centerCoordinate, latitudinalMeters: height, longitudinalMeters: height)
}

/// Degrees of longitude brought into -180 up to 180.
private func wrapped(_ longitude: Double) -> Double {
    let turned = (longitude + 180).truncatingRemainder(dividingBy: 360)
    return turned < 0 ? turned + 180 : turned - 180
}

/// The map rectangle that holds `region`; over the date line it reaches past the world's right edge.
func mapRect(of region: MKCoordinateRegion) -> MKMapRect {
    let north = region.center.latitude + region.span.latitudeDelta / 2
    let south = region.center.latitude - region.span.latitudeDelta / 2
    let width = min(region.span.longitudeDelta, 360)
    let west = width >= 360 ? -180 : wrapped(region.center.longitude - width / 2)
    let first = MKMapPoint(CLLocationCoordinate2D(latitude: min(north, 85), longitude: west))
    let second = MKMapPoint(CLLocationCoordinate2D(latitude: max(south, -85), longitude: west))
    let world = MKMapPoint(CLLocationCoordinate2D(latitude: 0, longitude: 180)).x
        - MKMapPoint(CLLocationCoordinate2D(latitude: 0, longitude: -180)).x
    return MKMapRect(x: first.x, y: first.y, width: world * width / 360, height: second.y - first.y)
}

/// The smallest region with all of `places`, with some room around them.
func region(around places: [CLLocationCoordinate2D]) -> MKCoordinateRegion? {
    guard let first = places.first else { return nil }
    var (south, north) = (first.latitude, first.latitude)
    for place in places.dropFirst() {
        (south, north) = (min(south, place.latitude), max(north, place.latitude))
    }
    // Longitudes go round: the shortest stretch with every place is what the widest gap leaves.
    let around = places.map { wrapped($0.longitude) }.sorted()
    var (gap, west) = (around[0] + 360 - around[around.count - 1], around[0])
    for (before, after) in zip(around, around.dropFirst()) where after - before > gap {
        (gap, west) = (after - before, after)
    }
    let center = CLLocationCoordinate2D(latitude: (south + north) / 2, longitude: wrapped(west + (360 - gap) / 2))
    let span = MKCoordinateSpan(
        latitudeDelta: max((north - south) * 1.4, 0.01),
        longitudeDelta: min(max((360 - gap) * 1.4, 0.01), 360))
    return MKCoordinateRegion(center: center, span: span)
}

public struct MapCameraBounds {
    let region: MKCoordinateRegion?
    let minimumDistance: Double?
    let maximumDistance: Double?

    public init(
        centerCoordinateBounds: MKCoordinateRegion, minimumDistance: Double? = nil, maximumDistance: Double? = nil
    ) {
        (region, self.minimumDistance, self.maximumDistance) =
            (centerCoordinateBounds, minimumDistance, maximumDistance)
    }

    public init(
        centerCoordinateBounds: MKMapRect, minimumDistance: Double? = nil, maximumDistance: Double? = nil
    ) {
        (region, self.minimumDistance, self.maximumDistance) =
            (MKCoordinateRegion(centerCoordinateBounds), minimumDistance, maximumDistance)
    }

    public init(minimumDistance: Double? = nil, maximumDistance: Double? = nil) {
        (region, self.minimumDistance, self.maximumDistance) = (nil, minimumDistance, maximumDistance)
    }

    /// `wanted` kept within these bounds.
    func holding(_ wanted: MKCoordinateRegion) -> MKCoordinateRegion {
        var seen = wanted
        if let region {
            let latitude = region.span.latitudeDelta / 2
            let longitude = region.span.longitudeDelta / 2
            seen.center.latitude = min(
                max(seen.center.latitude, region.center.latitude - latitude), region.center.latitude + latitude)
            // Measured the short way round, so that bounds over the date line hold too.
            let east = wrapped(seen.center.longitude - region.center.longitude)
            seen.center.longitude = wrapped(region.center.longitude + min(max(east, -longitude), longitude))
        }
        let distance = camera(seeing: seen).distance
        var held = distance
        if let minimumDistance { held = max(held, minimumDistance) }
        if let maximumDistance { held = min(held, maximumDistance) }
        if held != distance && distance > 0 {
            seen.span.latitudeDelta *= held / distance
            seen.span.longitudeDelta *= held / distance
        }
        return seen
    }
}

public struct MapCameraPosition: Equatable {
    enum Kind: Equatable {
        case automatic
        case camera(MapCamera)
        case region(Double, Double, Double, Double)
        case rect(Double, Double, Double, Double)
        case item(MKMapItem, Bool)
        indirect case user(Bool, MapCameraPosition)
    }

    let kind: Kind
    var movedByUser = false

    public static var automatic: MapCameraPosition { return MapCameraPosition(kind: .automatic) }

    public static func camera(_ camera: MapCamera) -> MapCameraPosition {
        return MapCameraPosition(kind: .camera(camera))
    }

    public static func region(_ region: MKCoordinateRegion) -> MapCameraPosition {
        return MapCameraPosition(kind: .region(
            region.center.latitude, region.center.longitude, region.span.latitudeDelta, region.span.longitudeDelta))
    }

    public static func rect(_ rect: MKMapRect) -> MapCameraPosition {
        return MapCameraPosition(kind: .rect(rect.origin.x, rect.origin.y, rect.size.width, rect.size.height))
    }

    public static func item(_ item: MKMapItem, allowsAutomaticPitch: Bool = true) -> MapCameraPosition {
        return MapCameraPosition(kind: .item(item, allowsAutomaticPitch))
    }

    public static func userLocation(followsHeading: Bool = false, fallback: MapCameraPosition) -> MapCameraPosition {
        return MapCameraPosition(kind: .user(followsHeading, fallback))
    }

    public var camera: MapCamera? {
        if case .camera(let camera) = kind { return camera }
        return nil
    }

    public var region: MKCoordinateRegion? {
        guard case .region(let latitude, let longitude, let height, let width) = kind else { return nil }
        return MKCoordinateRegion(
            center: CLLocationCoordinate2D(latitude: latitude, longitude: longitude),
            span: MKCoordinateSpan(latitudeDelta: height, longitudeDelta: width))
    }

    public var rect: MKMapRect? {
        guard case .rect(let x, let y, let width, let height) = kind else { return nil }
        return MKMapRect(x: x, y: y, width: width, height: height)
    }

    public var item: MKMapItem? {
        if case .item(let item, _) = kind { return item }
        return nil
    }

    public var positionedByUser: Bool { return movedByUser }

    public var followsUserLocation: Bool {
        if case .user = kind { return true }
        return false
    }

    public var followsUserHeading: Bool {
        if case .user(let heading, _) = kind { return heading }
        return false
    }

    public var fallbackPosition: MapCameraPosition? {
        if case .user(_, let fallback) = kind { return fallback }
        return nil
    }

    public var allowsAutomaticPitch: Bool {
        if case .item(_, let allows) = kind { return allows }
        return false
    }

    public static func == (a: MapCameraPosition, b: MapCameraPosition) -> Bool {
        return a.kind == b.kind && a.movedByUser == b.movedByUser
    }

    /// The region this position shows; `nil` leaves the map where it is.
    func shown(places: [CLLocationCoordinate2D], user: CLLocation?) -> MKCoordinateRegion? {
        switch kind {
        case .automatic: return SwiftUIRegion.around(places)
        case .camera(let camera): return SwiftUIRegion.seen(camera)
        case .region: return region
        case .rect: return rect.map { MKCoordinateRegion($0) }
        case .item(let item, _):
            return MKCoordinateRegion(
                center: item.placemark.coordinate, latitudinalMeters: 1000, longitudinalMeters: 1000)
        case .user(_, let fallback):
            guard let user else { return fallback.shown(places: places, user: nil) }
            return MKCoordinateRegion(center: user.coordinate, latitudinalMeters: 1000, longitudinalMeters: 1000)
        }
    }
}

/// The free functions above, where a member of the same name would hide them.
private enum SwiftUIRegion {
    static func around(_ places: [CLLocationCoordinate2D]) -> MKCoordinateRegion? { return region(around: places) }
    static func seen(_ camera: MapCamera) -> MKCoordinateRegion { return region(seenBy: camera) }
}

public struct MapCameraUpdateContext {
    public let camera: MapCamera
    public let region: MKCoordinateRegion
    public let rect: MKMapRect
}

public struct MapCameraUpdateFrequency {
    let isContinuous: Bool
    public static var onEnd: MapCameraUpdateFrequency { return MapCameraUpdateFrequency(isContinuous: false) }
    public static var continuous: MapCameraUpdateFrequency { return MapCameraUpdateFrequency(isContinuous: true) }
}

extension CLLocationCoordinate2D: @retroactive Animatable {
    public var animatableData: AnimatablePair<CLLocationDegrees, CLLocationDegrees> {
        get { return AnimatablePair(latitude, longitude) }
        set { (latitude, longitude) = (newValue.first, newValue.second) }
    }
}
