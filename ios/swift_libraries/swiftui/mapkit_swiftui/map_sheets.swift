// Look Around, the details of a place, and requests for a map's features.
//
// Used by programs that show a place in more detail.
// Uses SwiftUI's sheets. This phone has no street pictures, so Look Around says so.
//
// Main parts, in order: the Look Around views, a place's details, their modifiers, and the request.

import CoreLocation
import Foundation
import ObjectiveC
import SwiftUI

private struct NoStreetPictures: View {
    var body: some View {
        ContentUnavailableView("Look Around Unavailable", systemImage: "binoculars")
    }
}

@MainActor @preconcurrency public struct LookAroundPreview: View {
    @MainActor @preconcurrency public init(
        initialScene: MKLookAroundScene?, allowsNavigation: Bool = true, showsRoadLabels: Bool = true,
        pointsOfInterest: PointOfInterestCategories = .all, badgePosition: MKLookAroundBadgePosition = .topLeading
    ) {}

    @MainActor @preconcurrency public init(
        scene: Binding<MKLookAroundScene?>, allowsNavigation: Bool = true, showsRoadLabels: Bool = true,
        pointsOfInterest: PointOfInterestCategories = .all, badgePosition: MKLookAroundBadgePosition = .topLeading
    ) {}

    @MainActor @preconcurrency public var body: some View { NoStreetPictures() }
}

extension LookAroundPreview: Sendable {}

/// What is known of a place, with a small map when asked for.
private struct PlaceDetails: View {
    let item: MKMapItem
    let showsMap: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(item.name ?? "").font(.title2.weight(.bold))
            if let address = item.placemark.title { Text(address).foregroundStyle(.secondary) }
            if let phone = item.phoneNumber { Text(phone) }
            if let url = item.url { Link(url.absoluteString, destination: url) }
            if showsMap {
                Map(initialPosition: .item(item)) { Marker(item: item) }
                    .frame(minHeight: 180)
                    .clipShape(RoundedRectangle(cornerRadius: 12))
            }
            Spacer(minLength: 0)
        }
        .padding(20)
        .frame(minWidth: 260)
    }
}

extension View {
    @MainActor @preconcurrency public func lookAroundViewer(
        isPresented: Binding<Bool>, initialScene: MKLookAroundScene?, allowsNavigation: Bool = true,
        showsRoadLabels: Bool = true, pointsOfInterest: PointOfInterestCategories = .all,
        onDismiss: (() -> Void)? = nil
    ) -> some View {
        return sheet(isPresented: isPresented, onDismiss: onDismiss) { NoStreetPictures() }
    }

    @MainActor @preconcurrency public func lookAroundViewer(
        isPresented: Binding<Bool>, scene: Binding<MKLookAroundScene?>, allowsNavigation: Bool = true,
        showsRoadLabels: Bool = true, pointsOfInterest: PointOfInterestCategories = .all,
        onDismiss: (() -> Void)? = nil
    ) -> some View {
        return sheet(isPresented: isPresented, onDismiss: onDismiss) { NoStreetPictures() }
    }

    @MainActor @preconcurrency public func mapItemDetailSheet(
        isPresented: Binding<Bool>, item: MKMapItem?, displaysMap: Bool = true
    ) -> some View {
        return sheet(isPresented: isPresented) {
            if let item { PlaceDetails(item: item, showsMap: displaysMap) }
        }
    }

    @MainActor @preconcurrency public func mapItemDetailSheet(
        item: Binding<MKMapItem?>, displaysMap: Bool = true
    ) -> some View {
        return sheet(isPresented: Binding(
            get: { item.wrappedValue != nil }, set: { if !$0 { item.wrappedValue = nil } })
        ) {
            if let shown = item.wrappedValue { PlaceDetails(item: shown, showsMap: displaysMap) }
        }
    }

    @MainActor @preconcurrency public func mapItemDetailPopover(
        isPresented: Binding<Bool>, item: MKMapItem?, displaysMap: Bool = true,
        attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds)
    ) -> some View {
        return popover(isPresented: isPresented, attachmentAnchor: attachmentAnchor) {
            if let item { PlaceDetails(item: item, showsMap: displaysMap) }
        }
    }

    @MainActor @preconcurrency public func mapItemDetailPopover(
        isPresented: Binding<Bool>, item: MKMapItem?, displaysMap: Bool = true,
        attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds), arrowEdge: Edge
    ) -> some View {
        return popover(isPresented: isPresented, attachmentAnchor: attachmentAnchor, arrowEdge: arrowEdge) {
            if let item { PlaceDetails(item: item, showsMap: displaysMap) }
        }
    }

    @MainActor @preconcurrency public func mapItemDetailPopover(
        item: Binding<MKMapItem?>, displaysMap: Bool = true,
        attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds)
    ) -> some View {
        let isPresented = Binding(
            get: { item.wrappedValue != nil }, set: { if !$0 { item.wrappedValue = nil } })
        return popover(isPresented: isPresented, attachmentAnchor: attachmentAnchor) {
            if let shown = item.wrappedValue { PlaceDetails(item: shown, showsMap: displaysMap) }
        }
    }

    @MainActor @preconcurrency public func mapItemDetailPopover(
        item: Binding<MKMapItem?>, displaysMap: Bool = true,
        attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds), arrowEdge: Edge
    ) -> some View {
        let isPresented = Binding(
            get: { item.wrappedValue != nil }, set: { if !$0 { item.wrappedValue = nil } })
        return popover(isPresented: isPresented, attachmentAnchor: attachmentAnchor, arrowEdge: arrowEdge) {
            if let shown = item.wrappedValue { PlaceDetails(item: shown, showsMap: displaysMap) }
        }
    }
}

private var featureKey: UInt8 = 0

extension MKMapItemRequest {
    public convenience init(feature: MapFeature) {
        self.init(mapFeatureAnnotation: MKMapFeatureAnnotation())
        objc_setAssociatedObject(self, &featureKey, feature, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
    }

    public var feature: MapFeature {
        return mapFeature ?? MapFeature(latitude: 0, longitude: 0, name: nil, sort: .pointOfInterest)
    }

    public var mapFeature: MapFeature? {
        return objc_getAssociatedObject(self, &featureKey) as? MapFeature
    }
}
