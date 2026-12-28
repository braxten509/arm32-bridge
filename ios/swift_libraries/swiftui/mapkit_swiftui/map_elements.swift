// One thing on a map, as the map view draws it, and the looks of the built-in markers.
//
// Used by all map content and by `map_host.swift`.
// Uses SwiftUI's views for the pins and dots.
//
// Main parts, in order: an element, the marker's balloon, and the user's dot.

import CoreLocation
import Foundation
import SwiftUI

struct MapElement {
    enum Kind {
        /// A view at a place; `anchor` says which point of it lies there.
        case view(CLLocationCoordinate2D, AnyView, UnitPoint)
        /// A balloon with a picture inside and its title below.
        case marker(CLLocationCoordinate2D, label: AnyView, hasIcon: Bool)
        case line([CLLocationCoordinate2D])
        case area([CLLocationCoordinate2D])
        case circle(CLLocationCoordinate2D, CLLocationDistance)
        /// Where the player is, shown only when the program may know it.
        case user((UserLocation) -> AnyView, UnitPoint)
    }

    var kind: Kind
    var identity: [AnyHashable] = []
    var tag: AnyHashable?
    var isSelected = false
    var tint: AnyShapeStyle?
    var tintColor: Color?
    var fill: Color?
    var strokeColor: Color?
    var strokeStyle: StrokeStyle?
    var titles: Visibility = .automatic
    var subtitles: Visibility = .automatic
    var level: MKOverlayLevel = .aboveRoads
    var detail: MapItemDetailSelectionAccessoryStyle?
    var item: MKMapItem?

    var coordinates: [CLLocationCoordinate2D] {
        switch kind {
        case .view(let place, _, _), .marker(let place, _, _): return [place]
        case .line(let places), .area(let places): return places
        case .circle(let center, let radius):
            let latitude = radius / metersPerDegree
            let parallel: Double = center.latitude * Double.pi / 180.0
            let shrink: Double = Swift._cos(parallel)
            let longitude: Double = latitude / max(shrink, 0.01)
            return [
                CLLocationCoordinate2D(latitude: center.latitude + latitude, longitude: center.longitude + longitude),
                CLLocationCoordinate2D(latitude: center.latitude - latitude, longitude: center.longitude - longitude),
            ]
        case .user: return []
        }
    }
}

/// How many meters one degree of latitude is.
let metersPerDegree = 111_195.0

/// The balloon of a marker with its title.
struct MarkerBalloon: View {
    let label: AnyView
    let hasIcon: Bool
    let element: MapElement

    var body: some View {
        VStack(spacing: 2) {
            ZStack {
                Circle()
                    .fill(element.tint ?? AnyShapeStyle(Color.red))
                    .frame(width: side, height: side)
                    .shadow(radius: 2)
                if hasIcon {
                    label.labelStyle(.iconOnly).foregroundStyle(Color.white)
                } else {
                    Image(systemName: "mappin").foregroundStyle(Color.white)
                }
            }
            if element.titles != .hidden {
                label.labelStyle(.titleOnly).font(.caption)
            }
        }
        .fixedSize()
    }

    private var side: CGFloat { return element.isSelected ? 44 : 30 }
}

/// The blue dot where the player is.
struct UserDot: View {
    var body: some View {
        Circle()
            .fill(Color.blue)
            .frame(width: 18, height: 18)
            .overlay { Circle().stroke(Color.white, lineWidth: 3) }
            .shadow(radius: 3)
    }
}
