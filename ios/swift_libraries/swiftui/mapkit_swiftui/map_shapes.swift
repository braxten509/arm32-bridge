// Shapes drawn on a map: circles, areas and lines.
//
// Used by programs that show routes and regions.
// Uses MapKit's map points; a geodesic line follows the great circle.
//
// Main parts, in order: `MapCircle`, `MapPolygon`, `MapPolyline` and the great circle.

import CoreLocation
import Foundation
@_spi(Kits) import SwiftUI

public struct MapCircle {
    private let center: CLLocationCoordinate2D
    private let radius: CLLocationDistance

    public init(center coordinate: CLLocationCoordinate2D, radius: CLLocationDistance) {
        (center, self.radius) = (coordinate, radius)
    }

    public init(mapRect: MKMapRect) {
        let middle = MKMapPoint(x: mapRect.midX, y: mapRect.midY)
        let side = MKMapPoint(x: mapRect.maxX, y: mapRect.midY)
        self.init(center: middle.coordinate, radius: middle.distance(to: side))
    }

    public init(_ circle: MKCircle) {
        self.init(center: circle.coordinate, radius: circle.radius)
    }

    public static func _mapContentCount(inputs: _MapContentInputs) -> Int? { return 1 }

    public static func _makeMapContent(
        content: _GraphValue<MapCircle>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: [content.kitValue.element])
    }

    fileprivate var element: MapElement { return MapElement(kind: .circle(center, radius)) }
}

extension MapCircle: MapContent {
    public typealias Body = Never
}

extension MapCircle: MapLeaf {
    var elements: [MapElement] { return [element] }
}

public struct MapPolygon {
    private let coordinates: [CLLocationCoordinate2D]

    public init(coordinates: [CLLocationCoordinate2D]) { self.coordinates = coordinates }

    public init(points: [MKMapPoint]) { coordinates = points.map(\.coordinate) }

    public init(_ polygon: MKPolygon) { coordinates = places(of: polygon) }

    public static func _mapContentCount(inputs: _MapContentInputs) -> Int? { return 1 }

    public static func _makeMapContent(
        content: _GraphValue<MapPolygon>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: [content.kitValue.element])
    }

    fileprivate var element: MapElement { return MapElement(kind: .area(coordinates)) }
}

extension MapPolygon: MapContent {
    public typealias Body = Never
}

extension MapPolygon: MapLeaf {
    var elements: [MapElement] { return [element] }
}

private func places(of shape: MKMultiPoint) -> [CLLocationCoordinate2D] {
    let points = shape.points()
    return (0..<shape.pointCount).map { points[$0].coordinate }
}

public struct MapPolyline {
    public struct ContourStyle {
        let followsGlobe: Bool
        public static var straight: ContourStyle { return ContourStyle(followsGlobe: false) }
        public static var geodesic: ContourStyle { return ContourStyle(followsGlobe: true) }
    }

    private let coordinates: [CLLocationCoordinate2D]

    public init(coordinates: [CLLocationCoordinate2D], contourStyle: ContourStyle = .straight) {
        self.coordinates = contourStyle.followsGlobe ? greatCircle(through: coordinates) : coordinates
    }

    public init(points: [MKMapPoint], contourStyle: ContourStyle = .straight) {
        self.init(coordinates: points.map(\.coordinate), contourStyle: contourStyle)
    }

    public init(_ polyline: MKPolyline) { coordinates = places(of: polyline) }

    public init(_ route: MKRoute) { self.init(route.polyline) }

    public static func _mapContentCount(inputs: _MapContentInputs) -> Int? { return 1 }

    public static func _makeMapContent(
        content: _GraphValue<MapPolyline>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: [content.kitValue.element])
    }

    fileprivate var element: MapElement { return MapElement(kind: .line(coordinates)) }
}

extension MapPolyline: MapContent {
    public typealias Body = Never
}

extension MapPolyline: MapLeaf {
    var elements: [MapElement] { return [element] }
}

/// Points along the shortest way over the globe between each pair.
private func greatCircle(through places: [CLLocationCoordinate2D]) -> [CLLocationCoordinate2D] {
    let steps = 32
    var line: [CLLocationCoordinate2D] = []
    for (from, to) in zip(places, places.dropFirst()) {
        let first = direction(from)
        let second = direction(to)
        let dot: Double = first.x * second.x + first.y * second.y + first.z * second.z
        let bounded: Double = min(1.0, max(-1.0, dot))
        let angle: Double = acos(bounded)
        for step in 0..<steps {
            let part = Double(step) / Double(steps)
            guard angle > 0.000001 else {
                line.append(from)
                break
            }
            let whole: Double = Swift._sin(angle)
            let ahead: Double = (1.0 - part) * angle
            let behind: Double = part * angle
            let near: Double = Swift._sin(ahead) / whole
            let far: Double = Swift._sin(behind) / whole
            let x: Double = near * first.x + far * second.x
            let y: Double = near * first.y + far * second.y
            let z: Double = near * first.z + far * second.z
            line.append(place(x, y, z))
        }
    }
    if let last = places.last { line.append(last) }
    return line
}

private func direction(_ place: CLLocationCoordinate2D) -> (x: Double, y: Double, z: Double) {
    let latitude: Double = place.latitude * Double.pi / 180.0
    let longitude: Double = place.longitude * Double.pi / 180.0
    let flat: Double = Swift._cos(latitude)
    let x: Double = flat * Swift._cos(longitude)
    let y: Double = flat * Swift._sin(longitude)
    let z: Double = Swift._sin(latitude)
    return (x, y, z)
}

private func place(_ x: Double, _ y: Double, _ z: Double) -> CLLocationCoordinate2D {
    let flat: Double = sqrt(x * x + y * y)
    let latitude: Double = atan2(z, flat) * 180.0 / Double.pi
    let longitude: Double = atan2(y, x) * 180.0 / Double.pi
    return CLLocationCoordinate2D(latitude: latitude, longitude: longitude)
}
