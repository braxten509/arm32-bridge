// The button that shares where the player is, and then does the program's action.
//
// Used by programs that ask for the place only when the player wants it.
// Uses `CLLocationManager`: a tap asks for permission if none was given yet.
//
// Main parts, in order: the titles, the button, and the asking.

@_exported import CoreLocationUI
import CoreLocation
import SwiftUI

@MainActor @preconcurrency public struct LocationButton: View {
    public struct Title {
        let words: String

        public static let currentLocation = Title(words: "Current Location")
        public static let sendCurrentLocation = Title(words: "Send Current Location")
        public static let sendMyCurrentLocation = Title(words: "Send My Current Location")
        public static let shareCurrentLocation = Title(words: "Share Current Location")
        public static let shareMyCurrentLocation = Title(words: "Share My Current Location")
    }

    private let title: Title?
    private let action: () -> Void
    @State private var asking = LocationAsking()

    nonisolated public init(_ title: LocationButton.Title? = .currentLocation, action: @escaping () -> Void) {
        (self.title, self.action) = (title, action)
    }

    @MainActor @preconcurrency public var body: some View {
        Button {
            asking.share(then: action)
        } label: {
            Group {
                if let title {
                    Label(title.words, systemImage: "location.fill")
                } else {
                    Image(systemName: "location.fill")
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 9)
            .foregroundStyle(Color.white)
            .background(.tint)
            .clipShape(RoundedRectangle(cornerRadius: 8))
        }
        .buttonStyle(.plain)
    }
}

extension LocationButton: Sendable {}

/// Runs the action once the program may, or may not, know the place.
@MainActor private final class LocationAsking: NSObject, CLLocationManagerDelegate {
    private var manager: CLLocationManager?
    private var waiting: (() -> Void)?

    func share(then action: @escaping () -> Void) {
        let manager = self.manager ?? CLLocationManager()
        self.manager = manager
        manager.delegate = self
        guard manager.authorizationStatus == .notDetermined else { return action() }
        waiting = action
        manager.requestWhenInUseAuthorization()
    }

    func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        guard manager.authorizationStatus != .notDetermined, let waiting else { return }
        self.waiting = nil
        waiting()
    }
}
