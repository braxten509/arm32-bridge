// Views on a map: annotations, the player's place, and the older annotation kinds.
//
// Used by programs that put their own views at places.
// Uses the elements of `map_elements.swift`.
//
// Main parts, in order: `Annotation`, the user's place, and `MapAnnotation`, `MapPin` and `MapMarker`.

import CoreLocation
import Foundation
@_spi(Kits) import SwiftUI

@MainActor @preconcurrency
public struct Annotation<Label, Content>: MapContent, MapLeaf where Label: View, Content: View {
    private let coordinate: CLLocationCoordinate2D
    private let anchor: UnitPoint
    private let content: Content
    private let label: Label
    private var item: MKMapItem?

    @MainActor @preconcurrency public init(
        coordinate: CLLocationCoordinate2D, anchor: UnitPoint = .center, accessoryAnchor: UnitPoint,
        @ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label
    ) {
        (self.coordinate, self.anchor, self.content, self.label) = (coordinate, anchor, content(), label())
    }

    @MainActor @preconcurrency public init(
        coordinate: CLLocationCoordinate2D, anchor: UnitPoint = .center, @ViewBuilder content: () -> Content,
        @ViewBuilder label: () -> Label
    ) {
        (self.coordinate, self.anchor, self.content, self.label) = (coordinate, anchor, content(), label())
    }

    @MainActor @preconcurrency public init(
        _ titleKey: LocalizedStringKey, coordinate: CLLocationCoordinate2D, anchor: UnitPoint = .center,
        accessoryAnchor: UnitPoint, @ViewBuilder content: () -> Content
    ) where Label == Text {
        self.init(coordinate: coordinate, anchor: anchor, content: content, label: { Text(titleKey) })
    }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor @preconcurrency public init(
        _ titleResource: LocalizedStringResource, coordinate: CLLocationCoordinate2D, anchor: UnitPoint = .center,
        accessoryAnchor: UnitPoint, @ViewBuilder content: () -> Content
    ) where Label == Text {
        self.init(
            coordinate: coordinate,
            anchor: anchor,
            accessoryAnchor: accessoryAnchor,
            content: content,
            label: { Text(titleResource) }
        )
    }

    @MainActor @preconcurrency public init(
        _ titleKey: LocalizedStringKey, coordinate: CLLocationCoordinate2D, anchor: UnitPoint = .center,
        @ViewBuilder content: () -> Content
    ) where Label == Text {
        self.init(coordinate: coordinate, anchor: anchor, content: content, label: { Text(titleKey) })
    }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor @preconcurrency public init(
        _ titleResource: LocalizedStringResource, coordinate: CLLocationCoordinate2D, anchor: UnitPoint = .center,
        @ViewBuilder content: () -> Content
    ) where Label == Text {
        self.init(
            coordinate: coordinate,
            anchor: anchor,
            content: content,
            label: { Text(titleResource) }
        )
    }

    @MainActor @preconcurrency public init<S: StringProtocol>(
        _ title: S, coordinate: CLLocationCoordinate2D, anchor: UnitPoint = .center, accessoryAnchor: UnitPoint,
        @ViewBuilder content: () -> Content
    ) where Label == Text {
        self.init(coordinate: coordinate, anchor: anchor, content: content, label: { Text(title) })
    }

    @MainActor @preconcurrency public init<S: StringProtocol>(
        _ title: S, coordinate: CLLocationCoordinate2D, anchor: UnitPoint = .center,
        @ViewBuilder content: () -> Content
    ) where Label == Text {
        self.init(coordinate: coordinate, anchor: anchor, content: content, label: { Text(title) })
    }

    @MainActor @preconcurrency public init(
        item: MKMapItem, anchor: UnitPoint = .center, accessoryAnchor: UnitPoint = .center,
        @ViewBuilder content: () -> Content
    ) where Label == Text {
        let name = item.name ?? ""
        self.init(coordinate: item.placemark.coordinate, anchor: anchor, content: content, label: { Text(name) })
        self.item = item
    }

    @MainActor @preconcurrency public static func _mapContentCount(inputs: _MapContentInputs) -> Int? {
        return 1
    }

    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<Annotation<Label, Content>>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: content.kitValue.elements)
    }

    public typealias Body = Never

    var elements: [MapElement] {
        let shown = AnyView(VStack(spacing: 2) {
            content
            label.font(.caption)
        }.fixedSize())
        var element = MapElement(kind: .view(coordinate, shown, anchor))
        element.item = item
        return [element]
    }
}

extension Annotation: Sendable {}

// MARK: The player's place

public struct UserLocation {
    public var location: CLLocation? { return place }
    public var heading: CLHeading? { return facing }
    let place: CLLocation?
    let facing: CLHeading?
}

@MainActor @preconcurrency public struct DefaultUserAnnotationContent: View {
    nonisolated init() {}

    @MainActor @preconcurrency public var body: some View { UserDot() }
}

extension DefaultUserAnnotationContent: Sendable {}

@MainActor @preconcurrency public struct UserAnnotation<Content>: MapContent, MapLeaf where Content: View {
    private let anchor: UnitPoint
    private let content: (UserLocation) -> Content

    private init(anchor: UnitPoint, make: @escaping (UserLocation) -> Content) {
        (self.anchor, content) = (anchor, make)
    }

    @_disfavoredOverload @MainActor @preconcurrency public init(anchor: UnitPoint = .center)
    where Content == EmptyView {
        self.init(anchor: anchor, make: { _ in EmptyView() })
    }

    @MainActor @preconcurrency public init() where Content == DefaultUserAnnotationContent {
        self.init(anchor: .center, make: { _ in DefaultUserAnnotationContent() })
    }

    @MainActor @preconcurrency public init(
        anchor: UnitPoint = .center, @ViewBuilder content: @escaping () -> Content
    ) {
        self.init(anchor: anchor, make: { _ in content() })
    }

    @MainActor @preconcurrency public init(
        anchor: UnitPoint = .center, @ViewBuilder content: @escaping (UserLocation) -> Content
    ) {
        self.init(anchor: anchor, make: content)
    }

    @MainActor @preconcurrency public static func _mapContentCount(inputs: _MapContentInputs) -> Int? {
        return 1
    }

    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<UserAnnotation<Content>>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: content.kitValue.elements)
    }

    public typealias Body = Never

    var elements: [MapElement] {
        let content = self.content
        return [MapElement(kind: .user({ AnyView(content($0)) }, anchor))]
    }
}

extension UserAnnotation: Sendable {}

@MainActor @preconcurrency
public struct SelectedUserAnnotation<Content>: MapContent, MapLeaf where Content: View {
    private let anchor: UnitPoint
    private let content: (UserLocation) -> Content

    private init(anchor: UnitPoint, make: @escaping (UserLocation) -> Content) {
        (self.anchor, content) = (anchor, make)
    }

    @_disfavoredOverload @MainActor @preconcurrency public init(anchor: UnitPoint = .center)
    where Content == EmptyView {
        self.init(anchor: anchor, make: { _ in EmptyView() })
    }

    @MainActor @preconcurrency public init() where Content == DefaultUserAnnotationContent {
        self.init(anchor: .center, make: { _ in DefaultUserAnnotationContent() })
    }

    @MainActor @preconcurrency public init(
        anchor: UnitPoint = .center, @ViewBuilder content: @escaping () -> Content
    ) {
        self.init(anchor: anchor, make: { _ in content() })
    }

    @MainActor @preconcurrency public init(
        anchor: UnitPoint = .center, @ViewBuilder content: @escaping (UserLocation) -> Content
    ) {
        self.init(anchor: anchor, make: content)
    }

    @MainActor @preconcurrency public static func _mapContentCount(inputs: _MapContentInputs) -> Int? {
        return 1
    }

    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<SelectedUserAnnotation<Content>>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: content.kitValue.elements)
    }

    public typealias Body = Never

    var elements: [MapElement] {
        let content = self.content
        var element = MapElement(kind: .user({ AnyView(content($0)) }, anchor))
        element.isSelected = true
        return [element]
    }
}

extension SelectedUserAnnotation: Sendable {}

// MARK: The older annotation kinds

public struct _MapAnnotationData {
    let element: MapElement
}

public protocol MapAnnotationProtocol {
    var _annotationData: _MapAnnotationData { get }
}

public struct MapAnnotation<Content>: MapAnnotationProtocol where Content: View {
    private let coordinate: CLLocationCoordinate2D
    private let anchorPoint: CGPoint
    private let content: Content

    public init(
        coordinate: CLLocationCoordinate2D, anchorPoint: CGPoint = CGPoint(x: 0.5, y: 0.5),
        @ViewBuilder content: () -> Content
    ) {
        (self.coordinate, self.anchorPoint, self.content) = (coordinate, anchorPoint, content())
    }

    public var _annotationData: _MapAnnotationData {
        let anchor = UnitPoint(x: anchorPoint.x, y: anchorPoint.y)
        return _MapAnnotationData(element: MapElement(kind: .view(coordinate, AnyView(content), anchor)))
    }
}

public struct MapPin: MapAnnotationProtocol {
    private let coordinate: CLLocationCoordinate2D
    private let tint: Color?

    public init(coordinate: CLLocationCoordinate2D, tint: Color? = nil) {
        (self.coordinate, self.tint) = (coordinate, tint)
    }

    public var _annotationData: _MapAnnotationData {
        var element = MapElement(kind: .marker(coordinate, label: AnyView(EmptyView()), hasIcon: false))
        element.tint = tint.map { AnyShapeStyle($0) }
        element.titles = .hidden
        return _MapAnnotationData(element: element)
    }
}

public struct MapMarker: MapAnnotationProtocol {
    private let coordinate: CLLocationCoordinate2D
    private let tint: Color?

    public init(coordinate: CLLocationCoordinate2D, tint: Color? = nil) {
        (self.coordinate, self.tint) = (coordinate, tint)
    }

    public var _annotationData: _MapAnnotationData {
        var element = MapElement(kind: .marker(coordinate, label: AnyView(EmptyView()), hasIcon: false))
        element.tint = tint.map { AnyShapeStyle($0) }
        element.titles = .hidden
        return _MapAnnotationData(element: element)
    }
}
