// Puts the UIKit map on the screen with the program's controls above it.
//
// Used by the content views of `map_view.swift`.
// Uses `map_host.swift` and the settings of `map_settings.swift`.
//
// Main parts, in order: the screen, and the representable around the host.

import CoreLocation
import Foundation
import SwiftUI
import UIKit

struct MapScreen: View {
    let request: MapRequest
    let elements: [MapElement]
    @State private var link = MapLink()
    @Environment(\.mapSettings) private var settings
    @Environment(\.mapLink) private var reader

    var body: some View {
        MapRepresentable(request: request, elements: elements, settings: settings, link: reader ?? link)
            .overlay(alignment: .topTrailing) {
                if let controls = settings.controls, settings.controlVisibility != .hidden {
                    VStack(alignment: .trailing, spacing: 8) { controls }
                        .environment(\.mapLink, reader ?? link)
                        .padding(8)
                }
            }
    }
}

struct MapRepresentable: UIViewRepresentable {
    let request: MapRequest
    let elements: [MapElement]
    let settings: MapSettings
    let link: MapLink

    func makeUIView(context: Context) -> MapHost { return MapHost() }

    func updateUIView(_ host: MapHost, context: Context) {
        link.host = host
        if let scope = request.scope { MapLink.scoped[scope] = link }
        MapLink.latest = link
        host.show(request, elements, settings)
    }

    /// All the room there is.
    func sizeThatFits(_ proposal: ProposedViewSize, uiView: MapHost, context: Context) -> CGSize? {
        return proposal.replacingUnspecifiedDimensions(by: CGSize(width: 320, height: 240))
    }
}
