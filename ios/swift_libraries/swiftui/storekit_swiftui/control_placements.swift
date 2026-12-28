// Where the subscription shop's controls go, and how its buttons and their backgrounds are worded.
//
// Used by programs that set up a `SubscriptionStoreView`, and by the control styles.
// Uses nothing below.
//
// Main parts, in order: placement keys, the placement protocol, the button label, the control
// background, policy kinds and the multi-seat behavior.

import Foundation
@_spi(Kits) import SwiftUI

public struct SubscriptionStoreControlPlacementKey: Hashable, Sendable {
    let number: Int
    static var automaticKey: SubscriptionStoreControlPlacementKey { return Self(number: 0) }
    public static var scrollView: SubscriptionStoreControlPlacementKey { return Self(number: 1) }
    public static var bottomBar: SubscriptionStoreControlPlacementKey { return Self(number: 2) }
    public static var buttonsInBottomBar: SubscriptionStoreControlPlacementKey { return Self(number: 3) }
    public static var leading: SubscriptionStoreControlPlacementKey { return Self(number: 4) }
    public static var trailing: SubscriptionStoreControlPlacementKey { return Self(number: 5) }
    public static var bottom: SubscriptionStoreControlPlacementKey { return Self(number: 6) }
}

public protocol SubscriptionStoreControlPlacement: RawRepresentable
where Self.RawValue == SubscriptionStoreControlPlacementKey {
    static var automatic: Self { get }
}

public struct AutomaticSubscriptionStoreControlPlacement: SubscriptionStoreControlPlacement {
    public var rawValue: SubscriptionStoreControlPlacementKey { return key }
    private let key: SubscriptionStoreControlPlacementKey

    public init(rawValue: SubscriptionStoreControlPlacementKey) { key = rawValue }

    public static var automatic: AutomaticSubscriptionStoreControlPlacement { return Self(rawValue: .automaticKey) }
    public static var scrollView: AutomaticSubscriptionStoreControlPlacement { return Self(rawValue: .scrollView) }
    public static var bottomBar: AutomaticSubscriptionStoreControlPlacement { return Self(rawValue: .bottomBar) }
    public static var buttonsInBottomBar: AutomaticSubscriptionStoreControlPlacement {
        return Self(rawValue: .buttonsInBottomBar)
    }
}

public struct SubscriptionStoreButtonLabel: Hashable {
    var content: Int
    var lines: Int

    public static var automatic: SubscriptionStoreButtonLabel { return Self(content: 0, lines: 0) }
    public static var singleLine: SubscriptionStoreButtonLabel { return Self(content: 0, lines: 1) }
    public static var multiline: SubscriptionStoreButtonLabel { return Self(content: 0, lines: 2) }
    public static var action: SubscriptionStoreButtonLabel { return Self(content: 1, lines: 0) }
    public static var displayName: SubscriptionStoreButtonLabel { return Self(content: 2, lines: 0) }
    public static var price: SubscriptionStoreButtonLabel { return Self(content: 3, lines: 0) }
    public var singleLine: SubscriptionStoreButtonLabel { return Self(content: content, lines: 1) }
    public var multiline: SubscriptionStoreButtonLabel { return Self(content: content, lines: 2) }
    public var action: SubscriptionStoreButtonLabel { return Self(content: 1, lines: lines) }
    public var displayName: SubscriptionStoreButtonLabel { return Self(content: 2, lines: lines) }
    public var price: SubscriptionStoreButtonLabel { return Self(content: 3, lines: lines) }
}

public struct SubscriptionStoreControlBackground {
    let number: Int
    public static var automatic: SubscriptionStoreControlBackground { return Self(number: 0) }
    public static var gradientMaterial: SubscriptionStoreControlBackground { return Self(number: 1) }
    public static var gradientMaterialOnScroll: SubscriptionStoreControlBackground { return Self(number: 2) }
}

public struct SubscriptionStorePolicyKind: Hashable {
    private let number: Int
    public static var termsOfService: SubscriptionStorePolicyKind { return Self(number: 0) }
    public static var privacyPolicy: SubscriptionStorePolicyKind { return Self(number: 1) }
}

public struct MultiSeatInvitationBehavior: Equatable, Hashable, Sendable {
    private let number: Int
    public static let automatic = MultiSeatInvitationBehavior(number: 0)
    public static let manual = MultiSeatInvitationBehavior(number: 1)
}

extension ContainerBackgroundPlacement {
    public static var subscriptionStore: ContainerBackgroundPlacement {
        return ContainerBackgroundPlacement(number: 4)
    }
    public static var subscriptionStoreHeader: ContainerBackgroundPlacement {
        return ContainerBackgroundPlacement(number: 5)
    }
    public static var subscriptionStoreFullHeight: ContainerBackgroundPlacement {
        return ContainerBackgroundPlacement(number: 6)
    }
}
