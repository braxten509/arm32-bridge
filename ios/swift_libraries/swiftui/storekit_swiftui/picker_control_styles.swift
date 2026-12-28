// The subscription control styles where a plan is chosen first and confirmed with a button.
//
// Used by `SubscriptionStoreView` and by programs that set a style.
// Uses the picker of `subscription_controls.swift`.
//
// Main parts, in order: the arrangements, the picker styles, then the paged and compact ones.

import Foundation
import StoreKit
import SwiftUI

/// The plans below each other, with the button under them.
struct PickedPlanControls: View {
    let configuration: SubscriptionStoreControlStyleConfiguration

    var body: some View {
        SubscriptionStorePicker(configuration) { option in
            AutomaticSubscriptionStorePickerOptionLabel(option)
        } confirmation: { option in
            SubscriptionStoreButton(option)
        }
    }
}

/// The plans side by side, scrolling when there are many.
private struct SidewaysPlanControls: View {
    let configuration: SubscriptionStoreControlStyleConfiguration
    let width: CGFloat
    @State private var chosen: Product.ID?

    var body: some View {
        VStack(spacing: 12) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 10) {
                    ForEach(configuration.options) { option in card(option) }
                }
            }
            if let option = configuration.options.first(where: { $0.id == current }) {
                SubscriptionStoreButton(option)
            }
        }
    }

    private var current: Product.ID? { return chosen ?? configuration.options.first?.id }

    private func card(_ option: SubscriptionStoreControlStyleConfiguration.Option) -> some View {
        Button {
            chosen = option.id
        } label: {
            VStack(spacing: 4) {
                Text(option.subscription.displayName).font(.headline)
                Text(option.subscription.displayPrice).font(.subheadline)
            }
            .frame(width: width)
            .padding(12)
            .background {
                RoundedRectangle(cornerRadius: 12)
                    .stroke(option.id == current ? Color.accentColor : Color.secondary.opacity(0.3), lineWidth: 2)
            }
        }
        .buttonStyle(.plain)
    }
}

/// The places a picker's controls may be asked to go.
private let pickerPlaces: [SubscriptionStoreControlPlacementKey] = [.automaticKey, .scrollView, .buttonsInBottomBar]
private let pagedPlaces: [SubscriptionStoreControlPlacementKey] = [
    .automaticKey, .scrollView, .bottomBar, .buttonsInBottomBar,
]

@MainActor @preconcurrency public struct PickerSubscriptionStoreControlStyle: SubscriptionStoreControlStyle {
    public struct Placement: SubscriptionStoreControlPlacement {
        public var rawValue: SubscriptionStoreControlPlacementKey { return key }
        private let key: SubscriptionStoreControlPlacementKey

        public init?(rawValue: SubscriptionStoreControlPlacementKey) {
            guard pickerPlaces.contains(rawValue) else { return nil }
            key = rawValue
        }

        private init(_ key: SubscriptionStoreControlPlacementKey) { self.key = key }

        public static var automatic: Placement { return Placement(.automaticKey) }
        public static var scrollView: Placement { return Placement(.scrollView) }
        public static var buttonsInBottomBar: Placement { return Placement(.buttonsInBottomBar) }
    }

    @MainActor @preconcurrency public init() {}

    @MainActor @preconcurrency public func makeBody(configuration: Configuration) -> some View {
        PickedPlanControls(configuration: configuration)
    }
}

@MainActor @preconcurrency
public struct ProminentPickerSubscriptionStoreControlStyle: SubscriptionStoreControlStyle {
    public typealias Placement = PickerSubscriptionStoreControlStyle.Placement

    @MainActor @preconcurrency public init() {}

    @MainActor @preconcurrency public func makeBody(configuration: Configuration) -> some View {
        PickedPlanControls(configuration: configuration).controlSize(.large)
    }
}

@MainActor @preconcurrency public struct PagedPickerSubscriptionStoreControlStyle: SubscriptionStoreControlStyle {
    public struct Placement: SubscriptionStoreControlPlacement {
        public var rawValue: SubscriptionStoreControlPlacementKey { return key }
        private let key: SubscriptionStoreControlPlacementKey

        public init?(rawValue: SubscriptionStoreControlPlacementKey) {
            guard pagedPlaces.contains(rawValue) else { return nil }
            key = rawValue
        }

        private init(_ key: SubscriptionStoreControlPlacementKey) { self.key = key }

        public static var automatic: Placement { return Placement(.automaticKey) }
        public static var scrollView: Placement { return Placement(.scrollView) }
        public static var bottomBar: Placement { return Placement(.bottomBar) }
        public static var buttonsInBottomBar: Placement { return Placement(.buttonsInBottomBar) }
    }

    @MainActor @preconcurrency public init() {}

    @MainActor @preconcurrency public func makeBody(configuration: Configuration) -> some View {
        SidewaysPlanControls(configuration: configuration, width: 240)
    }
}

@MainActor @preconcurrency
public struct PagedProminentPickerSubscriptionStoreControlStyle: SubscriptionStoreControlStyle {
    public typealias Placement = PagedPickerSubscriptionStoreControlStyle.Placement

    @MainActor @preconcurrency public init() {}

    @MainActor @preconcurrency public func makeBody(configuration: Configuration) -> some View {
        SidewaysPlanControls(configuration: configuration, width: 280).controlSize(.large)
    }
}

@MainActor @preconcurrency
public struct CompactPickerSubscriptionStoreControlStyle: SubscriptionStoreControlStyle {
    public struct Placement: SubscriptionStoreControlPlacement {
        public var rawValue: SubscriptionStoreControlPlacementKey { return key }
        private let key: SubscriptionStoreControlPlacementKey

        public init?(rawValue: SubscriptionStoreControlPlacementKey) {
            guard pagedPlaces.contains(rawValue) else { return nil }
            key = rawValue
        }

        private init(_ key: SubscriptionStoreControlPlacementKey) { self.key = key }

        public static var automatic: Placement { return Placement(.automaticKey) }
        public static var scrollView: Placement { return Placement(.scrollView) }
        public static var bottomBar: Placement { return Placement(.bottomBar) }
        public static var buttonsInBottomBar: Placement { return Placement(.buttonsInBottomBar) }
    }

    @MainActor @preconcurrency public init() {}

    @MainActor @preconcurrency public func makeBody(configuration: Configuration) -> some View {
        SidewaysPlanControls(configuration: configuration, width: 110)
    }
}

extension PickerSubscriptionStoreControlStyle: Sendable {}
extension ProminentPickerSubscriptionStoreControlStyle: Sendable {}
extension PagedPickerSubscriptionStoreControlStyle: Sendable {}
extension PagedProminentPickerSubscriptionStoreControlStyle: Sendable {}
extension CompactPickerSubscriptionStoreControlStyle: Sendable {}

extension SubscriptionStoreControlStyle where Self == PickerSubscriptionStoreControlStyle {
    @MainActor @preconcurrency public static var picker: PickerSubscriptionStoreControlStyle {
        return PickerSubscriptionStoreControlStyle()
    }
}

extension SubscriptionStoreControlStyle where Self == ProminentPickerSubscriptionStoreControlStyle {
    @MainActor @preconcurrency public static var prominentPicker: ProminentPickerSubscriptionStoreControlStyle {
        return ProminentPickerSubscriptionStoreControlStyle()
    }
}

extension SubscriptionStoreControlStyle where Self == PagedPickerSubscriptionStoreControlStyle {
    @MainActor @preconcurrency public static var pagedPicker: PagedPickerSubscriptionStoreControlStyle {
        return PagedPickerSubscriptionStoreControlStyle()
    }
}

extension SubscriptionStoreControlStyle where Self == PagedProminentPickerSubscriptionStoreControlStyle {
    @MainActor @preconcurrency
    public static var pagedProminentPicker: PagedProminentPickerSubscriptionStoreControlStyle {
        return PagedProminentPickerSubscriptionStoreControlStyle()
    }
}

extension SubscriptionStoreControlStyle where Self == CompactPickerSubscriptionStoreControlStyle {
    @MainActor @preconcurrency public static var compactPicker: CompactPickerSubscriptionStoreControlStyle {
        return CompactPickerSubscriptionStoreControlStyle()
    }
}
