// `Marker` and `SelectedMarker`: a balloon at a place, with a title and maybe a picture.
//
// Used by programs that mark places.
// Uses the balloon of `map_elements.swift`.
//
// Main parts, in order: `Marker` and its initializers, then the same for a selected one.

import CoreLocation
import Foundation
@_spi(Kits) import SwiftUI

@MainActor @preconcurrency public struct Marker<Label>: MapContent, MapLeaf where Label: View {
    private let coordinate: CLLocationCoordinate2D
    private let label: Label
    private var item: MKMapItem?
    private var hasIcon = false

    @MainActor @preconcurrency public init(coordinate: CLLocationCoordinate2D, @ViewBuilder label: () -> Label) {
        (self.coordinate, self.label) = (coordinate, label())
    }

    private init(coordinate: CLLocationCoordinate2D, label: Label, hasIcon: Bool, item: MKMapItem? = nil) {
        (self.coordinate, self.label, self.hasIcon, self.item) = (coordinate, label, hasIcon, item)
    }

    @MainActor @preconcurrency public init(_ titleKey: LocalizedStringKey, coordinate: CLLocationCoordinate2D)
    where Label == Text {
        self.init(coordinate: coordinate, label: Text(titleKey), hasIcon: false)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor @preconcurrency
    public init(_ titleResource: LocalizedStringResource, coordinate: CLLocationCoordinate2D)
    where Label == Text {
        self.init(
            coordinate: coordinate,
            label: { Text(titleResource) }
        )
    }

    @_disfavoredOverload @MainActor @preconcurrency
    public init<S: StringProtocol>(_ title: S, coordinate: CLLocationCoordinate2D) where Label == Text {
        self.init(coordinate: coordinate, label: Text(title), hasIcon: false)
    }

    @MainActor @preconcurrency
    public init(_ titleKey: LocalizedStringKey, monogram: Text, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Text> {
        self.init(
            coordinate: coordinate, label: SwiftUI.Label { Text(titleKey) } icon: { monogram }, hasIcon: true)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor @preconcurrency
    public init(_ titleResource: LocalizedStringResource, monogram: Text, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Text> {
        self.init(
            coordinate: coordinate,
            label: {
                SwiftUI.Label {
                    Text(titleResource)
                } icon: {
                    monogram
                }
            }
        )
    }

    @_disfavoredOverload @MainActor @preconcurrency
    public init<S: StringProtocol>(_ title: S, monogram: Text, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Text> {
        self.init(
            coordinate: coordinate, label: SwiftUI.Label { Text(title) } icon: { monogram }, hasIcon: true)
    }

    @MainActor @preconcurrency
    public init(_ titleKey: LocalizedStringKey, systemImage: String, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Image> {
        self.init(coordinate: coordinate, label: SwiftUI.Label(titleKey, systemImage: systemImage), hasIcon: true)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor @preconcurrency
    public init(_ titleResource: LocalizedStringResource, systemImage: String, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Image> {
        self.init(
            coordinate: coordinate,
            label: {
                SwiftUI.Label {
                    Text(titleResource)
                } icon: {
                    Image(systemName: systemImage)
                }
            }
        )
    }

    @_disfavoredOverload @MainActor @preconcurrency
    public init<S: StringProtocol>(_ title: S, systemImage: String, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Image> {
        self.init(coordinate: coordinate, label: SwiftUI.Label(title, systemImage: systemImage), hasIcon: true)
    }

    @MainActor @preconcurrency
    public init(_ titleKey: LocalizedStringKey, image: String, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Image> {
        self.init(coordinate: coordinate, label: SwiftUI.Label(titleKey, image: image), hasIcon: true)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor @preconcurrency
    public init(_ titleResource: LocalizedStringResource, image: String, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Image> {
        self.init(
            coordinate: coordinate,
            label: {
                SwiftUI.Label {
                    Text(titleResource)
                } icon: {
                    Image(image)
                }
            }
        )
    }

    @_disfavoredOverload @MainActor @preconcurrency
    public init<S: StringProtocol>(_ title: S, image: String, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Image> {
        self.init(coordinate: coordinate, label: SwiftUI.Label(title, image: image), hasIcon: true)
    }

    @MainActor @preconcurrency public init(item: MKMapItem) where Label == Text {
        self.init(
            coordinate: item.placemark.coordinate, label: Text(item.name ?? ""), hasIcon: false, item: item)
    }

    @MainActor @preconcurrency public static func _mapContentCount(inputs: _MapContentInputs) -> Int? {
        return 1
    }

    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<Marker<Label>>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: content.kitValue.elements)
    }

    public typealias Body = Never

    var elements: [MapElement] {
        var element = MapElement(kind: .marker(coordinate, label: AnyView(label), hasIcon: hasIcon))
        element.item = item
        return [element]
    }
}

extension Marker: Sendable {}

@MainActor @preconcurrency public struct SelectedMarker<Label>: MapContent, MapLeaf where Label: View {
    private let coordinate: CLLocationCoordinate2D
    private let label: Label
    private var item: MKMapItem?
    private var hasIcon = false

    @MainActor @preconcurrency public init(coordinate: CLLocationCoordinate2D, @ViewBuilder label: () -> Label) {
        (self.coordinate, self.label) = (coordinate, label())
    }

    private init(coordinate: CLLocationCoordinate2D, label: Label, hasIcon: Bool, item: MKMapItem? = nil) {
        (self.coordinate, self.label, self.hasIcon, self.item) = (coordinate, label, hasIcon, item)
    }

    @MainActor @preconcurrency public init(_ titleKey: LocalizedStringKey, coordinate: CLLocationCoordinate2D)
    where Label == Text {
        self.init(coordinate: coordinate, label: Text(titleKey), hasIcon: false)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor @preconcurrency
    public init(_ titleResource: LocalizedStringResource, coordinate: CLLocationCoordinate2D)
    where Label == Text {
        self.init(
            coordinate: coordinate,
            label: { Text(titleResource) }
        )
    }

    @_disfavoredOverload @MainActor @preconcurrency
    public init<S: StringProtocol>(_ title: S, coordinate: CLLocationCoordinate2D) where Label == Text {
        self.init(coordinate: coordinate, label: Text(title), hasIcon: false)
    }

    @MainActor @preconcurrency
    public init(_ titleKey: LocalizedStringKey, monogram: Text, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Text> {
        self.init(
            coordinate: coordinate, label: SwiftUI.Label { Text(titleKey) } icon: { monogram }, hasIcon: true)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor @preconcurrency
    public init(_ titleResource: LocalizedStringResource, monogram: Text, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Text> {
        self.init(
            coordinate: coordinate,
            label: {
                SwiftUI.Label {
                    Text(titleResource)
                } icon: {
                    monogram
                }
            }
        )
    }

    @_disfavoredOverload @MainActor @preconcurrency
    public init<S: StringProtocol>(_ title: S, monogram: Text, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Text> {
        self.init(
            coordinate: coordinate, label: SwiftUI.Label { Text(title) } icon: { monogram }, hasIcon: true)
    }

    @MainActor @preconcurrency
    public init(_ titleKey: LocalizedStringKey, systemImage: String, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Image> {
        self.init(coordinate: coordinate, label: SwiftUI.Label(titleKey, systemImage: systemImage), hasIcon: true)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor @preconcurrency
    public init(_ titleResource: LocalizedStringResource, systemImage: String, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Image> {
        self.init(
            coordinate: coordinate,
            label: {
                SwiftUI.Label {
                    Text(titleResource)
                } icon: {
                    Image(systemName: systemImage)
                }
            }
        )
    }

    @_disfavoredOverload @MainActor @preconcurrency
    public init<S: StringProtocol>(_ title: S, systemImage: String, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Image> {
        self.init(coordinate: coordinate, label: SwiftUI.Label(title, systemImage: systemImage), hasIcon: true)
    }

    @MainActor @preconcurrency
    public init(_ titleKey: LocalizedStringKey, image: String, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Image> {
        self.init(coordinate: coordinate, label: SwiftUI.Label(titleKey, image: image), hasIcon: true)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor @preconcurrency
    public init(_ titleResource: LocalizedStringResource, image: String, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Image> {
        self.init(
            coordinate: coordinate,
            label: {
                SwiftUI.Label {
                    Text(titleResource)
                } icon: {
                    Image(image)
                }
            }
        )
    }

    @_disfavoredOverload @MainActor @preconcurrency
    public init<S: StringProtocol>(_ title: S, image: String, coordinate: CLLocationCoordinate2D)
    where Label == SwiftUI.Label<Text, Image> {
        self.init(coordinate: coordinate, label: SwiftUI.Label(title, image: image), hasIcon: true)
    }

    @MainActor @preconcurrency public init(item: MKMapItem) where Label == Text {
        self.init(
            coordinate: item.placemark.coordinate, label: Text(item.name ?? ""), hasIcon: false, item: item)
    }

    @MainActor @preconcurrency public init(feature: MKMapItem) where Label == Text {
        self.init(item: feature)
    }

    @MainActor @preconcurrency public static func _mapContentCount(inputs: _MapContentInputs) -> Int? {
        return 1
    }

    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<SelectedMarker<Label>>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: content.kitValue.elements)
    }

    public typealias Body = Never

    var elements: [MapElement] {
        var element = MapElement(kind: .marker(coordinate, label: AnyView(label), hasIcon: hasIcon))
        element.item = item
        element.isSelected = true
        return [element]
    }
}

extension SelectedMarker: Sendable {}
