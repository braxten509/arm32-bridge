// `Map`: the view and its initializers.
//
// Used by programs that show a map.
// Uses `map_screen.swift`, which puts the UIKit map and the elements on the screen.
//
// Main parts, in order: what a map was asked to do, the content views, `Map`, its older
// initializers, and the newer ones.

import CoreLocation
import Foundation
import SwiftUI

/// What one map was asked to show and do.
struct MapRequest {
    var position: Binding<MapCameraPosition>?
    var initial: MapCameraPosition = .automatic
    var region: Binding<MKCoordinateRegion>?
    var rect: Binding<MKMapRect>?
    var bounds: MapCameraBounds?
    var modes: MapInteractionModes = .all
    var scope: Namespace.ID?
    var showsUser = false
    var tracking: Binding<MapUserTrackingMode>?
    /// The tag now selected, and how a tap selects another.
    var selected: (() -> AnyHashable?)?
    var select: ((AnyHashable?) -> Void)?
}

/// The selection of a binding of any hashable value.
private func request<Value: Hashable>(_ request: MapRequest, selecting selection: Binding<Value?>) -> MapRequest {
    var request = request
    request.selected = { selection.wrappedValue.map { AnyHashable($0) } }
    request.select = { tag in selection.wrappedValue = tag?.base as? Value }
    return request
}

@MainActor @preconcurrency
public struct MapContentView<SelectionValue, Content>: View where SelectionValue: Hashable, Content: MapContent {
    let request: MapRequest
    let content: Content

    @MainActor @preconcurrency public var body: some View {
        MapScreen(request: request, elements: mapElements(content))
    }
}

extension MapContentView: Sendable {}

@MainActor @preconcurrency
public struct MapSelectableContentView<SelectionValue, Content>: View
where SelectionValue: MapSelectable, Content: MapContent {
    let request: MapRequest
    let content: Content

    @MainActor @preconcurrency public var body: some View {
        MapScreen(request: request, elements: mapElements(content))
    }
}

extension MapSelectableContentView: Sendable {}

@MainActor @preconcurrency public struct _DefaultMapContent: View {
    let request: MapRequest

    @MainActor @preconcurrency public var body: some View {
        MapScreen(request: request, elements: [])
    }
}

extension _DefaultMapContent: Sendable {}

@MainActor @preconcurrency
public struct _DefaultAnnotatedMapContent<Items>: View
where Items: RandomAccessCollection, Items.Element: Identifiable {
    let request: MapRequest
    let elements: () -> [MapElement]

    @MainActor @preconcurrency public var body: some View {
        MapScreen(request: request, elements: elements())
    }
}

extension _DefaultAnnotatedMapContent: Sendable {}

@MainActor @preconcurrency public struct Map<Content>: View where Content: View {
    private let content: Content

    private init(showing content: Content) { self.content = content }

    @MainActor @preconcurrency public var body: some View { content }

    @MainActor @preconcurrency public init<Items, Annotation: MapAnnotationProtocol>(
        mapRect: Binding<MKMapRect>, interactionModes: MapInteractionModes = .all, showsUserLocation: Bool = false,
        userTrackingMode: Binding<MapUserTrackingMode>? = nil, annotationItems: Items,
        annotationContent: @escaping (Items.Element) -> Annotation
    ) where Content == _DefaultAnnotatedMapContent<Items> {
        let request = MapRequest(
            rect: mapRect, modes: interactionModes, showsUser: showsUserLocation, tracking: userTrackingMode)
        self.init(showing: _DefaultAnnotatedMapContent(
            request: request, elements: { annotated(annotationItems, annotationContent) }))
    }

    @MainActor @preconcurrency public init<Items, Annotation: MapAnnotationProtocol>(
        coordinateRegion: Binding<MKCoordinateRegion>, interactionModes: MapInteractionModes = .all,
        showsUserLocation: Bool = false, userTrackingMode: Binding<MapUserTrackingMode>? = nil,
        annotationItems: Items, annotationContent: @escaping (Items.Element) -> Annotation
    ) where Content == _DefaultAnnotatedMapContent<Items> {
        let request = MapRequest(
            region: coordinateRegion, modes: interactionModes, showsUser: showsUserLocation,
            tracking: userTrackingMode)
        self.init(showing: _DefaultAnnotatedMapContent(
            request: request, elements: { annotated(annotationItems, annotationContent) }))
    }

    @MainActor @preconcurrency public init(
        mapRect: Binding<MKMapRect>, interactionModes: MapInteractionModes = .all, showsUserLocation: Bool = false,
        userTrackingMode: Binding<MapUserTrackingMode>? = nil
    ) where Content == _DefaultMapContent {
        self.init(showing: _DefaultMapContent(request: MapRequest(
            rect: mapRect, modes: interactionModes, showsUser: showsUserLocation, tracking: userTrackingMode)))
    }

    @MainActor @preconcurrency public init(
        coordinateRegion: Binding<MKCoordinateRegion>, interactionModes: MapInteractionModes = .all,
        showsUserLocation: Bool = false, userTrackingMode: Binding<MapUserTrackingMode>? = nil
    ) where Content == _DefaultMapContent {
        self.init(showing: _DefaultMapContent(request: MapRequest(
            region: coordinateRegion, modes: interactionModes, showsUser: showsUserLocation,
            tracking: userTrackingMode)))
    }
}

extension Map: Sendable {}

private func annotated<Items: RandomAccessCollection, Annotation: MapAnnotationProtocol>(
    _ items: Items, _ make: (Items.Element) -> Annotation
) -> [MapElement] where Items.Element: Identifiable {
    return items.map { item in
        var element = make(item)._annotationData.element
        element.identity = [AnyHashable(item.id)]
        return element
    }
}

extension Map {
    private init<SelectionValue: Hashable, C: MapContent>(_ request: MapRequest, _ made: C)
    where Content == MapContentView<SelectionValue, C> {
        self.init(showing: MapContentView(request: request, content: made))
    }

    private init<SelectionValue: MapSelectable, C: MapContent>(selectable request: MapRequest, _ made: C)
    where Content == MapSelectableContentView<SelectionValue, C> {
        self.init(showing: MapSelectableContentView(request: request, content: made))
    }

    // MARK: Without a selection

    @MainActor @preconcurrency public init(
        bounds: MapCameraBounds? = nil, interactionModes: MapInteractionModes = .all, scope: Namespace.ID? = nil
    ) where Content == MapContentView<Never, EmptyMapContent> {
        self.init(MapRequest(bounds: bounds, modes: interactionModes, scope: scope), EmptyMapContent())
    }

    @MainActor @preconcurrency public init<C: MapContent>(
        bounds: MapCameraBounds? = nil, interactionModes: MapInteractionModes = .all, scope: Namespace.ID? = nil,
        @MapContentBuilder content: () -> C
    ) where Content == MapContentView<Never, C> {
        self.init(MapRequest(bounds: bounds, modes: interactionModes, scope: scope), content())
    }

    @MainActor @preconcurrency public init(
        initialPosition: MapCameraPosition, bounds: MapCameraBounds? = nil,
        interactionModes: MapInteractionModes = .all, scope: Namespace.ID? = nil
    ) where Content == MapContentView<Never, EmptyMapContent> {
        self.init(
            MapRequest(initial: initialPosition, bounds: bounds, modes: interactionModes, scope: scope),
            EmptyMapContent())
    }

    @MainActor @preconcurrency public init<C: MapContent>(
        initialPosition: MapCameraPosition, bounds: MapCameraBounds? = nil,
        interactionModes: MapInteractionModes = .all, scope: Namespace.ID? = nil,
        @MapContentBuilder content: () -> C
    ) where Content == MapContentView<Never, C> {
        self.init(
            MapRequest(initial: initialPosition, bounds: bounds, modes: interactionModes, scope: scope), content())
    }

    @MainActor @preconcurrency public init(
        position: Binding<MapCameraPosition>, bounds: MapCameraBounds? = nil,
        interactionModes: MapInteractionModes = .all, scope: Namespace.ID? = nil
    ) where Content == MapContentView<Never, EmptyMapContent> {
        self.init(
            MapRequest(position: position, bounds: bounds, modes: interactionModes, scope: scope), EmptyMapContent())
    }

    @MainActor @preconcurrency public init<C: MapContent>(
        position: Binding<MapCameraPosition>, bounds: MapCameraBounds? = nil,
        interactionModes: MapInteractionModes = .all, scope: Namespace.ID? = nil,
        @MapContentBuilder content: () -> C
    ) where Content == MapContentView<Never, C> {
        self.init(MapRequest(position: position, bounds: bounds, modes: interactionModes, scope: scope), content())
    }

    // MARK: Selecting a value of the program's own

    @_disfavoredOverload @MainActor @preconcurrency public init<SelectedValue: Hashable>(
        bounds: MapCameraBounds? = nil, interactionModes: MapInteractionModes = .all,
        selection: Binding<SelectedValue?>, scope: Namespace.ID? = nil
    ) where Content == MapContentView<SelectedValue, EmptyMapContent> {
        let asked = MapRequest(bounds: bounds, modes: interactionModes, scope: scope)
        self.init(request(asked, selecting: selection), EmptyMapContent())
    }

    @_disfavoredOverload @MainActor @preconcurrency public init<SelectedValue: Hashable, C: MapContent>(
        bounds: MapCameraBounds? = nil, interactionModes: MapInteractionModes = .all,
        selection: Binding<SelectedValue?>, scope: Namespace.ID? = nil, @MapContentBuilder content: () -> C
    ) where Content == MapContentView<SelectedValue, C> {
        let asked = MapRequest(bounds: bounds, modes: interactionModes, scope: scope)
        self.init(request(asked, selecting: selection), content())
    }

    @_disfavoredOverload @MainActor @preconcurrency public init<SelectedValue: Hashable, C: MapContent>(
        initialPosition: MapCameraPosition, bounds: MapCameraBounds? = nil,
        interactionModes: MapInteractionModes = .all, selection: Binding<SelectedValue?>, scope: Namespace.ID? = nil,
        @MapContentBuilder content: () -> C
    ) where Content == MapContentView<SelectedValue, C> {
        let asked = MapRequest(initial: initialPosition, bounds: bounds, modes: interactionModes, scope: scope)
        self.init(request(asked, selecting: selection), content())
    }

    @_disfavoredOverload @MainActor @preconcurrency public init<SelectedValue: Hashable, C: MapContent>(
        position: Binding<MapCameraPosition>, bounds: MapCameraBounds? = nil,
        interactionModes: MapInteractionModes = .all, selection: Binding<SelectedValue?>, scope: Namespace.ID? = nil,
        @MapContentBuilder content: () -> C
    ) where Content == MapContentView<SelectedValue, C> {
        let asked = MapRequest(position: position, bounds: bounds, modes: interactionModes, scope: scope)
        self.init(request(asked, selecting: selection), content())
    }

    // MARK: Selecting a feature of the map, which shows none

    @MainActor @preconcurrency public init(
        bounds: MapCameraBounds? = nil, interactionModes: MapInteractionModes = .all,
        selection: Binding<MapFeature?>, scope: Namespace.ID? = nil
    ) where Content == MapContentView<MapFeature, EmptyMapContent> {
        self.init(MapRequest(bounds: bounds, modes: interactionModes, scope: scope), EmptyMapContent())
    }

    @MainActor @preconcurrency public init<C: MapContent>(
        bounds: MapCameraBounds? = nil, interactionModes: MapInteractionModes = .all,
        selection: Binding<MapFeature?>, scope: Namespace.ID? = nil, @MapContentBuilder content: () -> C
    ) where Content == MapContentView<MapFeature, C> {
        self.init(MapRequest(bounds: bounds, modes: interactionModes, scope: scope), content())
    }

    @MainActor @preconcurrency public init(
        initialPosition: MapCameraPosition, bounds: MapCameraBounds? = nil,
        interactionModes: MapInteractionModes = .all, selection: Binding<MapFeature?>, scope: Namespace.ID? = nil
    ) where Content == MapContentView<MapFeature, EmptyMapContent> {
        self.init(
            MapRequest(initial: initialPosition, bounds: bounds, modes: interactionModes, scope: scope),
            EmptyMapContent())
    }

    @MainActor @preconcurrency public init<C: MapContent>(
        initialPosition: MapCameraPosition, bounds: MapCameraBounds? = nil,
        interactionModes: MapInteractionModes = .all, selection: Binding<MapFeature?>, scope: Namespace.ID? = nil,
        @MapContentBuilder content: () -> C
    ) where Content == MapContentView<MapFeature, C> {
        self.init(
            MapRequest(initial: initialPosition, bounds: bounds, modes: interactionModes, scope: scope), content())
    }

    @MainActor @preconcurrency public init(
        position: Binding<MapCameraPosition>, bounds: MapCameraBounds? = nil,
        interactionModes: MapInteractionModes = .all, selection: Binding<MapFeature?>, scope: Namespace.ID? = nil
    ) where Content == MapContentView<MapFeature, EmptyMapContent> {
        self.init(
            MapRequest(position: position, bounds: bounds, modes: interactionModes, scope: scope), EmptyMapContent())
    }

    @MainActor @preconcurrency public init<C: MapContent>(
        position: Binding<MapCameraPosition>, bounds: MapCameraBounds? = nil,
        interactionModes: MapInteractionModes = .all, selection: Binding<MapFeature?>, scope: Namespace.ID? = nil,
        @MapContentBuilder content: () -> C
    ) where Content == MapContentView<MapFeature, C> {
        self.init(MapRequest(position: position, bounds: bounds, modes: interactionModes, scope: scope), content())
    }

    // MARK: Selecting content and features alike

    @MainActor @preconcurrency public init<SelectedValue: MapSelectable, C: MapContent>(
        bounds: MapCameraBounds? = nil, interactionModes: MapInteractionModes = .all,
        selection: Binding<SelectedValue?>, scope: Namespace.ID? = nil, @MapContentBuilder content: () -> C
    ) where Content == MapSelectableContentView<SelectedValue, C> {
        let asked = MapRequest(bounds: bounds, modes: interactionModes, scope: scope)
        self.init(selectable: selectable(asked, selection), content())
    }

    @MainActor @preconcurrency public init<SelectedValue: MapSelectable, C: MapContent>(
        initialPosition: MapCameraPosition, bounds: MapCameraBounds? = nil,
        interactionModes: MapInteractionModes = .all, selection: Binding<SelectedValue?>, scope: Namespace.ID? = nil,
        @MapContentBuilder content: () -> C
    ) where Content == MapSelectableContentView<SelectedValue, C> {
        let asked = MapRequest(initial: initialPosition, bounds: bounds, modes: interactionModes, scope: scope)
        self.init(selectable: selectable(asked, selection), content())
    }

    @MainActor @preconcurrency public init<SelectedValue: MapSelectable, C: MapContent>(
        position: Binding<MapCameraPosition>, bounds: MapCameraBounds? = nil,
        interactionModes: MapInteractionModes = .all, selection: Binding<SelectedValue?>, scope: Namespace.ID? = nil,
        @MapContentBuilder content: () -> C
    ) where Content == MapSelectableContentView<SelectedValue, C> {
        let asked = MapRequest(position: position, bounds: bounds, modes: interactionModes, scope: scope)
        self.init(selectable: selectable(asked, selection), content())
    }
}

/// A selection of the program's tags, wrapped in the selection's own type.
private func selectable<Value: MapSelectable>(_ request: MapRequest, _ selection: Binding<Value?>) -> MapRequest {
    var request = request
    request.selected = {
        guard let value = selection.wrappedValue else { return nil }
        let wrapped = Mirror(reflecting: value).descendant("own", "some")
        return (wrapped as? any Hashable).map { AnyHashable($0) } ?? AnyHashable(value)
    }
    request.select = { tag in
        if let kind = Value.self as? any TagSelectable.Type {
            selection.wrappedValue = kind.init(tag: tag) as? Value
        } else {
            selection.wrappedValue = tag?.base as? Value
        }
    }
    return request
}
