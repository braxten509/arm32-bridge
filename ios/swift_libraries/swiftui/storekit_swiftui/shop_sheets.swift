// The shop's own sheets: managing subscriptions, codes, refunds, advertisements.
//
// Used by programs that ask the system to show one of them.
// Uses UIKit's alerts: there is no store on this phone, so each sheet says so or ends with that error.
//
// Main parts, in order: telling that a sheet isn't there, then one modifier for each sheet.

import Foundation
import StoreKit
import SwiftUI
import UIKit

/// Says that the store isn't there, once the binding asks for a sheet, and then calls `closed`.
private struct NoStoreSheet: ViewModifier {
    @Binding var isPresented: Bool
    let title: String
    let closed: () -> Void

    func body(content: Content) -> some View {
        content.alert(title, isPresented: $isPresented) {
            Button("OK", role: .cancel) {}
        } message: {
            Text("This isn’t available here.")
        }
        .onChange(of: isPresented) { wasShown, isShown in
            if wasShown && !isShown { closed() }
        }
    }
}

/// Ends a request for a sheet at once with `finish`, for calls that only tell an outcome.
private struct RefusedSheet: ViewModifier {
    @Binding var isPresented: Bool
    let finish: () -> Void

    func body(content: Content) -> some View {
        content.task(id: isPresented) { @MainActor in
            guard isPresented else { return }
            isPresented = false
            finish()
        }
    }
}

extension View {
    nonisolated public func manageSubscriptionsSheet(isPresented: Binding<Bool>) -> some View {
        return modifier(NoStoreSheet(isPresented: isPresented, title: "Subscriptions", closed: {}))
    }

    nonisolated public func manageSubscriptionsSheet(
        isPresented: Binding<Bool>, subscriptionGroupID: String
    ) -> some View {
        return modifier(NoStoreSheet(isPresented: isPresented, title: "Subscriptions", closed: {}))
    }

    nonisolated public func offerCodeRedemption(
        isPresented: Binding<Bool>,
        onCompletion: @escaping @MainActor (Result<Void, any Error>) -> Void = { _ in }
    ) -> some View {
        return modifier(NoStoreSheet(isPresented: isPresented, title: "Redeem Code") {
            MainActor.assumeIsolated { onCompletion(.failure(StoreKitError.notAvailableInStorefront)) }
        })
    }

    nonisolated public func offerCodeRedemption(
        options: Set<RedeemOption>, isPresented: Binding<Bool>,
        onCompletion: @escaping @MainActor (Result<VerificationResult<StoreKit.Transaction>, any Error>) -> Void
    ) -> some View {
        return modifier(NoStoreSheet(isPresented: isPresented, title: "Redeem Code") {
            MainActor.assumeIsolated { onCompletion(.failure(StoreKitError.userCancelled)) }
        })
    }

    @preconcurrency nonisolated public func refundRequestSheet(
        for transactionID: StoreKit.Transaction.ID, isPresented: Binding<Bool>,
        onDismiss: (@MainActor (
            Result<StoreKit.Transaction.RefundRequestStatus, StoreKit.Transaction.RefundRequestError>
        ) -> ())? = nil
    ) -> some View {
        return modifier(RefusedSheet(isPresented: isPresented) {
            MainActor.assumeIsolated { onDismiss?(.failure(.failed)) }
        })
    }

    nonisolated public func appStoreOverlay(
        isPresented: Binding<Bool>, configuration: @escaping () -> SKOverlay.Configuration
    ) -> some View {
        return task(id: isPresented.wrappedValue) { @MainActor in
            let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
            guard let scene else { return }
            if isPresented.wrappedValue {
                SKOverlay(configuration: configuration()).present(in: scene)
            } else {
                SKOverlay.dismiss(in: scene)
            }
        }
    }

    nonisolated public func appStoreMerchandising(
        isPresented: Binding<Bool>, kind: AppStoreMerchandisingKind,
        onDismiss: ((Result<AppStoreMerchandisingKind.PresentationResult, any Error>) async -> ())? = nil
    ) -> some View {
        nonisolated(unsafe) let told = onDismiss
        return modifier(RefusedSheet(isPresented: isPresented) {
            Task { @MainActor in await told?(.failure(StoreKitError.notAvailableInStorefront)) }
        })
    }

    @MainActor @preconcurrency public func multiSeatInvitationSheet(
        isPresented: Binding<Bool>, originalTransactionID: UInt64,
        onCompletion: @escaping @MainActor (Result<Void, any Error>) -> Void = { _ in }
    ) -> some View {
        return modifier(RefusedSheet(isPresented: isPresented) {
            MainActor.assumeIsolated { onCompletion(.failure(StoreKitError.notAvailableInStorefront)) }
        })
    }

    @MainActor @preconcurrency public func multiSeatDataSharingConsentSheet(
        isPresented: Binding<Bool>, originalTransactionID: UInt64,
        onCompletion: @escaping @MainActor (Result<Void, any Error>) -> Void = { _ in }
    ) -> some View {
        return modifier(RefusedSheet(isPresented: isPresented) {
            MainActor.assumeIsolated { onCompletion(.failure(StoreKitError.notAvailableInStorefront)) }
        })
    }
}
