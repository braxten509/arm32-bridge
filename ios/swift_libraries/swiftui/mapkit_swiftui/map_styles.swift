// How a map looks and what can be done with it: styles, points of interest, modes and features.
//
// Used by programs that set up a `Map`.
// Uses MapKit's configuration classes' values.
//
// Main parts, in order: interaction and tracking modes, points of interest, styles, detail
// accessories, features and selections.

import CoreLocation
import Foundation
import SwiftUI

public struct MapInteractionModes: OptionSet {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let pan = MapInteractionModes(rawValue: 1)
    public static let zoom = MapInteractionModes(rawValue: 2)
    public static let all = MapInteractionModes(rawValue: 15)
}

extension MapInteractionModes {
    public static let rotate = MapInteractionModes(rawValue: 4)
    public static let pitch = MapInteractionModes(rawValue: 8)
}

public enum MapUserTrackingMode {
    case none
    case follow
    case followWithHeading
}

extension MapUserTrackingMode: Equatable {}
extension MapUserTrackingMode: Hashable {}

public struct PointOfInterestCategories {
    let included: [MKPointOfInterestCategory]?
    let excluded: [MKPointOfInterestCategory]?
    var showsNone = false

    public static var all: PointOfInterestCategories {
        return PointOfInterestCategories(included: nil, excluded: nil)
    }

    public static func including(_ categories: [MKPointOfInterestCategory]) -> PointOfInterestCategories {
        return PointOfInterestCategories(included: categories, excluded: nil)
    }

    public static func including(_ categories: MKPointOfInterestCategory...) -> PointOfInterestCategories {
        return including(categories)
    }

    public static func excluding(_ categories: [MKPointOfInterestCategory]) -> PointOfInterestCategories {
        return PointOfInterestCategories(included: nil, excluded: categories)
    }

    public static func excluding(_ categories: MKPointOfInterestCategory...) -> PointOfInterestCategories {
        return excluding(categories)
    }

    public static var excludingAll: PointOfInterestCategories {
        return PointOfInterestCategories(included: nil, excluded: nil, showsNone: true)
    }

    var filter: MKPointOfInterestFilter {
        if showsNone { return .excludingAll }
        if let included { return MKPointOfInterestFilter(including: included) }
        if let excluded { return MKPointOfInterestFilter(excluding: excluded) }
        return .includingAll
    }
}

extension PointOfInterestCategories: ExpressibleByArrayLiteral {
    public init(arrayLiteral: MKPointOfInterestCategory...) {
        self.init(included: arrayLiteral, excluded: nil)
    }
}

public struct MapStyle {
    public struct Elevation {
        let number: Int
        public static var automatic: Elevation { return Elevation(number: 0) }
        public static var flat: Elevation { return Elevation(number: 1) }
        public static var realistic: Elevation { return Elevation(number: 2) }
    }

    public struct StandardEmphasis {
        let number: Int
        public static var automatic: StandardEmphasis { return StandardEmphasis(number: 0) }
        public static var muted: StandardEmphasis { return StandardEmphasis(number: 1) }
    }

    let mapType: MKMapType
    var elevation: Elevation = .automatic
    var emphasis: StandardEmphasis = .automatic
    var pointsOfInterest: PointOfInterestCategories = .all
    var showsTraffic = false

    public static var standard: MapStyle { return MapStyle(mapType: .standard) }
    public static var imagery: MapStyle { return MapStyle(mapType: .satellite) }
    public static var hybrid: MapStyle { return MapStyle(mapType: .hybrid) }

    public static func standard(
        elevation: Elevation = .automatic, emphasis: StandardEmphasis = .automatic,
        pointsOfInterest: PointOfInterestCategories = .all, showsTraffic: Bool = false
    ) -> MapStyle {
        return MapStyle(
            mapType: .standard, elevation: elevation, emphasis: emphasis, pointsOfInterest: pointsOfInterest,
            showsTraffic: showsTraffic)
    }

    public static func imagery(elevation: Elevation = .automatic) -> MapStyle {
        return MapStyle(mapType: .satellite, elevation: elevation)
    }

    public static func hybrid(
        elevation: Elevation = .automatic, pointsOfInterest: PointOfInterestCategories = .all,
        showsTraffic: Bool = false
    ) -> MapStyle {
        return MapStyle(
            mapType: .hybrid, elevation: elevation, pointsOfInterest: pointsOfInterest, showsTraffic: showsTraffic)
    }
}

public struct MapItemDetailSelectionAccessoryStyle {
    let number: Int

    public static var automatic: MapItemDetailSelectionAccessoryStyle { return Self(number: 0) }

    public struct CalloutStyle {
        let number: Int
        public static var automatic: CalloutStyle { return CalloutStyle(number: 0) }
        public static var full: CalloutStyle { return CalloutStyle(number: 1) }
        public static var compact: CalloutStyle { return CalloutStyle(number: 2) }
    }

    public static var callout: MapItemDetailSelectionAccessoryStyle { return Self(number: 1) }

    public static func callout(_ style: CalloutStyle = .automatic) -> MapItemDetailSelectionAccessoryStyle {
        return Self(number: 1 + style.number * 8)
    }

    public static var sheet: MapItemDetailSelectionAccessoryStyle { return Self(number: 2) }
    public static var caption: MapItemDetailSelectionAccessoryStyle { return Self(number: 3) }
}

/// A place the map itself shows. This phone's map shows none, so programs are never handed one.
public struct MapFeature {
    public struct FeatureKind {
        let number: Int
        public static var pointOfInterest: FeatureKind { return FeatureKind(number: 0) }
        public static var territory: FeatureKind { return FeatureKind(number: 1) }
        public static var physicalFeature: FeatureKind { return FeatureKind(number: 2) }
    }

    let latitude: Double
    let longitude: Double
    let name: String?
    let sort: FeatureKind

    public var coordinate: CLLocationCoordinate2D {
        return CLLocationCoordinate2D(latitude: latitude, longitude: longitude)
    }

    public var title: String? { return name }
    public var kind: MapFeature.FeatureKind { return sort }
    public var backgroundColor: Color? { return nil }
    public var image: Image? { return nil }
    public var pointOfInterestCategory: MKPointOfInterestCategory? { return nil }
}

extension MapFeature: Equatable {
    public static func == (lhs: MapFeature, rhs: MapFeature) -> Bool {
        return lhs.latitude == rhs.latitude && lhs.longitude == rhs.longitude && lhs.name == rhs.name
    }
}

extension MapFeature: Hashable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(latitude)
        hasher.combine(longitude)
        hasher.combine(name)
    }
}

extension MapFeature: Sendable {}

extension MapFeature.FeatureKind: Equatable {
    public static func == (lhs: MapFeature.FeatureKind, rhs: MapFeature.FeatureKind) -> Bool {
        return lhs.number == rhs.number
    }
}

public protocol MapSelectable: Hashable {
    var feature: MapFeature? { get }
    init(_ feature: MapFeature?)
}

extension Never: MapSelectable {
    public var feature: MapFeature? {
        get { return nil }
        set {}
    }

    public init(_ feature: MapFeature?) { fatalError("Nothing is ever selected on such a map") }
}

/// A selection that can be made from the tag of a program's own content.
protocol TagSelectable {
    init?(tag: AnyHashable?)
}

public struct MapSelection<SelectionValue>: MapSelectable where SelectionValue: Hashable {
    private let own: SelectionValue?
    private let found: MapFeature?

    public var value: SelectionValue? { return own }
    public var feature: MapFeature? { return found }

    public init(_ value: SelectionValue) {
        (own, found) = (value, nil)
    }

    public init(_ feature: MapFeature?) {
        (own, found) = (nil, feature)
    }
}

extension MapSelection: Sendable {}

extension MapSelection: TagSelectable {
    init?(tag: AnyHashable?) {
        guard let value = tag?.base as? SelectionValue else { return nil }
        self.init(value)
    }
}
