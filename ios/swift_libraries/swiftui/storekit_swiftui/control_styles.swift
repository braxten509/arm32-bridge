// The protocol of subscription control styles and the styles that show buttons.
//
// Used by `SubscriptionStoreView` and by programs that set a style.
// Uses the configuration and the controls of this folder.
//
// Main parts, in order: the protocol, choosing a style, the automatic style and the buttons style.

import Foundation
import StoreKit
import SwiftUI

@preconcurrency @MainActor public protocol SubscriptionStoreControlStyle {
    associatedtype Body: View
    associatedtype Placement: SubscriptionStoreControlPlacement = AutomaticSubscriptionStoreControlPlacement
    typealias Configuration = SubscriptionStoreControlStyleConfiguration
    @ViewBuilder @MainActor @preconcurrency func makeBody(configuration: Self.Configuration) -> Self.Body
}

extension SubscriptionStoreControlStyle {
    public typealias SubscriptionPickerOption = SubscriptionStorePickerOption
    public typealias SubscribeButton = SubscriptionStoreButton
    public typealias SubscriptionPicker = SubscriptionStorePicker
}

/// Draws the controls with the style set, or the automatic one.
struct StyledPlanControls: View {
    let configuration: SubscriptionStoreControlStyleConfiguration
    @Environment(\.shop) private var shop

    var body: some View {
        if let style = shop.controlStyle {
            draw(style)
        } else {
            draw(AutomaticSubscriptionStoreControlStyle())
        }
    }

    private func draw<Style: SubscriptionStoreControlStyle>(_ style: Style) -> AnyView {
        return AnyView(style.makeBody(configuration: configuration))
    }
}

/// A button for one plan, a picker for several.
private struct AutomaticPlanControls: View {
    let configuration: SubscriptionStoreControlStyleConfiguration

    var body: some View {
        if configuration.options.count == 1 {
            SubscriptionStoreButton(configuration.options[0])
        } else {
            PickedPlanControls(configuration: configuration)
        }
    }
}

@MainActor @preconcurrency public struct AutomaticSubscriptionStoreControlStyle: SubscriptionStoreControlStyle {
    public struct Placement: SubscriptionStoreControlPlacement {
        public var rawValue: SubscriptionStoreControlPlacementKey { return .automaticKey }

        public init?(rawValue: SubscriptionStoreControlPlacementKey) {
            guard rawValue == .automaticKey else { return nil }
        }

        init() {}

        public static var automatic: AutomaticSubscriptionStoreControlStyle.Placement { return Placement() }
    }

    @MainActor @preconcurrency public init() {}

    @MainActor @preconcurrency public func makeBody(configuration: Configuration) -> some View {
        AutomaticPlanControls(configuration: configuration)
    }
}

extension AutomaticSubscriptionStoreControlStyle: Sendable {}

extension SubscriptionStoreControlStyle where Self == AutomaticSubscriptionStoreControlStyle {
    @MainActor @preconcurrency public static var automatic: AutomaticSubscriptionStoreControlStyle {
        return AutomaticSubscriptionStoreControlStyle()
    }
}

@MainActor @preconcurrency public struct ButtonsSubscriptionStoreControlStyle: SubscriptionStoreControlStyle {
    public struct Placement: SubscriptionStoreControlPlacement {
        public var rawValue: SubscriptionStoreControlPlacementKey { return key }
        private let key: SubscriptionStoreControlPlacementKey

        public init?(rawValue: SubscriptionStoreControlPlacementKey) {
            guard [.automaticKey, .scrollView, .bottomBar].contains(rawValue) else { return nil }
            key = rawValue
        }

        private init(_ key: SubscriptionStoreControlPlacementKey) { self.key = key }

        public static var automatic: Placement { return Placement(.automaticKey) }
        public static var scrollView: Placement { return Placement(.scrollView) }
        public static var bottomBar: Placement { return Placement(.bottomBar) }
    }

    @MainActor @preconcurrency public init() {}

    @MainActor @preconcurrency public func makeBody(configuration: Configuration) -> some View {
        VStack(spacing: 10) {
            ForEach(configuration.options) { option in
                SubscriptionStoreButton(option)
            }
        }
    }
}

extension ButtonsSubscriptionStoreControlStyle: Sendable {}

extension SubscriptionStoreControlStyle where Self == ButtonsSubscriptionStoreControlStyle {
    @MainActor @preconcurrency public static var buttons: ButtonsSubscriptionStoreControlStyle {
        return ButtonsSubscriptionStoreControlStyle()
    }
}
