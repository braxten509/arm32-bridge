// The settings a program puts on its subscription shop.
//
// Used by programs that change how `SubscriptionStoreView` looks and what its buttons do.
// Uses the shop's settings of `store_settings.swift`.
//
// Main parts, in order: the control style and its backgrounds, buttons and policies, and what only
// inlined code calls.

import Foundation
import StoreKit
import SwiftUI

/// The paint behind the controls for one of the built-in backgrounds.
func controlStyle(of background: SubscriptionStoreControlBackground) -> AnyShapeStyle? {
    return background.number == 0 ? nil : AnyShapeStyle(Color.secondary.opacity(0.08))
}

extension View {
    nonisolated public func subscriptionStoreControlStyle(
        _ style: some SubscriptionStoreControlStyle
    ) -> some View {
        return shopSetting { $0.controlStyle = style }
    }

    nonisolated public func subscriptionStoreControlStyle<S>(_ style: S, placement: S.Placement) -> some View
    where S: SubscriptionStoreControlStyle {
        let key = MainActor.assumeIsolated { placement.rawValue }
        return shopSetting { settings in
            settings.controlStyle = style
            settings.controlPlacement = key
        }
    }

    nonisolated public func subscriptionStoreOptionGroupStyle(
        _ style: some SubscriptionOptionGroupStyle
    ) -> some View {
        return shopSetting { style._transformStyle(&$0.groupStyle) }
    }

    nonisolated public func subscriptionStoreControlIcon(
        @ViewBuilder icon: @escaping (Product, Product.SubscriptionInfo) -> some View
    ) -> some View {
        return shopSetting { $0.controlIcon = { AnyView(icon($0, $1)) } }
    }

    nonisolated public func subscriptionStoreControlBackground(_ backgroundStyle: some ShapeStyle) -> some View {
        let style = AnyShapeStyle(backgroundStyle)
        return shopSetting { $0.controlBackground = style }
    }

    nonisolated public func subscriptionStoreControlBackground(
        _ backgroundStyle: SubscriptionStoreControlBackground
    ) -> some View {
        return shopSetting { $0.controlBackground = controlStyle(of: backgroundStyle) }
    }

    nonisolated public func subscriptionStorePickerItemBackground(_ backgroundStyle: some ShapeStyle) -> some View {
        let own = (style: AnyShapeStyle(backgroundStyle), shape: AnyShape(RoundedRectangle(cornerRadius: 12)))
        return shopSetting { $0.pickerItemBackground = own }
    }

    nonisolated public func subscriptionStorePickerItemBackground(
        _ backgroundStyle: some ShapeStyle, in shape: some Shape
    ) -> some View {
        let own = (style: AnyShapeStyle(backgroundStyle), shape: AnyShape(shape))
        return shopSetting { $0.pickerItemBackground = own }
    }

    nonisolated public func subscriptionStoreButtonLabel(_ label: SubscriptionStoreButtonLabel) -> some View {
        return shopSetting { $0.buttonLabel = label }
    }

    nonisolated public func subscriptionStoreSignInAction(_ action: (() -> ())?) -> some View {
        return shopSetting { $0.signInAction = action }
    }

    nonisolated public func subscriptionStorePolicyDestination(
        url: URL, for button: SubscriptionStorePolicyKind
    ) -> some View {
        return shopSetting { $0.policyURLs[button] = url }
    }

    nonisolated public func subscriptionStorePolicyDestination(
        for button: SubscriptionStorePolicyKind, @ViewBuilder destination: () -> some View
    ) -> some View {
        let shown = AnyView(destination())
        return shopSetting { $0.policyDestinations[button] = shown }
    }

    nonisolated public func subscriptionStorePolicyForegroundStyle(_ style: some ShapeStyle) -> some View {
        let primary = AnyShapeStyle(style)
        return shopSetting { $0.policyStyle = (primary, nil) }
    }

    nonisolated public func subscriptionStorePolicyForegroundStyle(
        _ primary: some ShapeStyle, _ secondary: some ShapeStyle
    ) -> some View {
        let (first, second) = (AnyShapeStyle(primary), AnyShapeStyle(secondary))
        return shopSetting { $0.policyStyle = (first, second) }
    }

    nonisolated public func multiSeatInvitationBehavior(_ behavior: MultiSeatInvitationBehavior) -> some View {
        return shopSetting { _ in }
    }

    // MARK: Used by inlined code

    @usableFromInline
    @MainActor @preconcurrency
    internal func automaticSubscriptionStorePickerItemBackgroundInternal(
        _ style: (some ShapeStyle)?
    ) -> some View {
        let own = style.map { (style: AnyShapeStyle($0), shape: AnyShape(RoundedRectangle(cornerRadius: 12))) }
        return shopSetting { $0.pickerItemBackground = own }
    }

    @usableFromInline
    @MainActor @preconcurrency
    internal func subscriptionStorePickerOptionStrokeInternal(
        style: some ShapeStyle, lineWidth: CGFloat = 1.0
    ) -> some View {
        return overlay { RoundedRectangle(cornerRadius: 12).stroke(style, lineWidth: lineWidth) }
    }
}
