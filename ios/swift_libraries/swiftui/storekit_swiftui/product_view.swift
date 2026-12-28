// `ProductView`: one thing the shop sells, as the shop describes it.
//
// Used by programs that show a product by itself, and by `StoreView`.
// Uses the shop's answer from `store_tasks.swift` and the styles of `product_view_styles.swift`.
//
// Main parts, in order: the phases of an icon, the placeholder, the view, and its inner view.

import Foundation
import StoreKit
import SwiftUI

public enum ProductIconPhase {
    case success(Image)
    case failure(any Error)
    case unavailable
    case loading
}

extension ProductIconPhase {
    public var promotionalIcon: Image? {
        if case .success(let image) = self { return image }
        return nil
    }

    public var error: (any Error)? {
        if case .failure(let error) = self { return error }
        return nil
    }
}

@MainActor @preconcurrency public struct AutomaticProductPlaceholderIcon: View {
    nonisolated init() {}

    @MainActor @preconcurrency public var body: some View {
        RoundedRectangle(cornerRadius: 12).fill(Color.secondary.opacity(0.2))
    }
}

extension AutomaticProductPlaceholderIcon: Sendable {}

@MainActor @preconcurrency
public struct ProductView<Icon, PlaceholderIcon>: View where Icon: View, PlaceholderIcon: View {
    private let id: Product.ID?
    private let product: Product?
    private let icon: ((ProductIconPhase) -> AnyView)?
    private let placeholder: AnyView?
    private let configuration: ProductViewStyleConfiguration?

    private nonisolated init(
        id: Product.ID?, product: Product?, icon: ((ProductIconPhase) -> AnyView)?, placeholder: AnyView?,
        configuration: ProductViewStyleConfiguration? = nil
    ) {
        (self.id, self.product, self.icon, self.placeholder) = (id, product, icon, placeholder)
        self.configuration = configuration
    }

    nonisolated public init(
        id productID: Product.ID, @ViewBuilder icon: @escaping (ProductIconPhase) -> Icon,
        @ViewBuilder placeholderIcon: () -> PlaceholderIcon
    ) {
        self.init(
            id: productID, product: nil, icon: { AnyView(icon($0)) }, placeholder: AnyView(placeholderIcon()))
    }

    nonisolated public init(
        id productID: Product.ID, prefersPromotionalIcon: Bool = false, @ViewBuilder icon: () -> Icon,
        @ViewBuilder placeholderIcon: () -> PlaceholderIcon
    ) {
        let made = AnyView(icon())
        self.init(id: productID, product: nil, icon: { _ in made }, placeholder: AnyView(placeholderIcon()))
    }

    nonisolated public init(
        id productID: Product.ID, prefersPromotionalIcon: Bool = false, @ViewBuilder icon: () -> Icon
    ) where PlaceholderIcon == AutomaticProductPlaceholderIcon {
        let made = AnyView(icon())
        self.init(
            id: productID, product: nil, icon: { _ in made },
            placeholder: AnyView(AutomaticProductPlaceholderIcon()))
    }

    nonisolated public init(id productID: Product.ID, prefersPromotionalIcon: Bool = false)
    where Icon == EmptyView, PlaceholderIcon == EmptyView {
        self.init(id: productID, product: nil, icon: nil, placeholder: nil)
    }

    nonisolated public init(_ product: Product, @ViewBuilder icon: @escaping (ProductIconPhase) -> Icon)
    where PlaceholderIcon == EmptyView {
        self.init(id: product.id, product: product, icon: { AnyView(icon($0)) }, placeholder: nil)
    }

    nonisolated public init(
        _ product: Product, prefersPromotionalIcon: Bool = false, @ViewBuilder icon: () -> Icon
    ) where PlaceholderIcon == EmptyView {
        let made = AnyView(icon())
        self.init(id: product.id, product: product, icon: { _ in made }, placeholder: nil)
    }

    nonisolated public init(_ product: Product, prefersPromotionalIcon: Bool = true)
    where Icon == EmptyView, PlaceholderIcon == EmptyView {
        self.init(id: product.id, product: product, icon: nil, placeholder: nil)
    }

    nonisolated public init(_ configuration: ProductViewStyleConfiguration)
    where Icon == ProductViewStyleConfiguration.Icon, PlaceholderIcon == ProductViewStyleConfiguration.Icon {
        self.init(id: nil, product: nil, icon: nil, placeholder: nil, configuration: configuration)
    }

    @MainActor @preconcurrency public var body: some View {
        if let configuration {
            StyledProduct(configuration: configuration)
        } else {
            LoadedProduct(id: id ?? "", product: product, icon: icon, placeholder: placeholder)
        }
    }
}

extension ProductView: Sendable {}

/// Asks the shop about a product and hands what it says to the style.
private struct LoadedProduct: View {
    let id: Product.ID
    let product: Product?
    let icon: ((ProductIconPhase) -> AnyView)?
    let placeholder: AnyView?
    @State private var answer: Product.TaskState = .loading
    @State private var isOwned = false
    @Environment(\.shop) private var shop

    var body: some View {
        StyledProduct(configuration: configuration)
            .task(id: id) { @MainActor in
                if product == nil { answer = await askShop(for: id) }
                isOwned = await StoreKit.Transaction.currentEntitlement(for: id) != nil
            }
    }

    private var configuration: ProductViewStyleConfiguration {
        let state = product.map { Product.TaskState.success($0) } ?? answer
        var shown: AnyView?
        if case .loading = state {
            shown = placeholder ?? icon?(.loading)
        } else {
            shown = icon?(.unavailable)
        }
        return ProductViewStyleConfiguration(
            state: state, icon: ProductViewStyleConfiguration.Icon(content: shown),
            hasCurrentEntitlement: isOwned, descriptionVisibility: shop.descriptionVisibility, settings: shop)
    }
}
