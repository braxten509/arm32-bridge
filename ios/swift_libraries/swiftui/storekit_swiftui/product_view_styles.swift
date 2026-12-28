// How a product looks: the style protocol, what a style is given, and the built-in styles.
//
// Used by `ProductView` and `StoreView`, and by programs that write a style of their own.
// Uses the shop's settings from `store_settings.swift`.
//
// Main parts, in order: the protocol, the configuration, choosing a style, the built-in styles,
// and the arrangement they share.

import Foundation
import StoreKit
import SwiftUI

@preconcurrency @MainActor public protocol ProductViewStyle {
    typealias Configuration = ProductViewStyleConfiguration
    associatedtype Body: View
    @ViewBuilder @MainActor @preconcurrency func makeBody(configuration: Self.Configuration) -> Self.Body
}

public struct ProductViewStyleConfiguration {
    @MainActor @preconcurrency public struct Icon: View {
        let content: AnyView?

        @MainActor @preconcurrency public var body: some View { content }
    }

    public let state: Product.TaskState
    public let icon: ProductViewStyleConfiguration.Icon
    public let hasCurrentEntitlement: Bool
    public let descriptionVisibility: Visibility
    let settings: ShopSettings

    public var product: Product? { return state.product }

    public func purchase() {
        guard let product else { return }
        nonisolated(unsafe) let settings = self.settings
        Task { @MainActor in _ = await buy(product, settings) }
    }
}

extension ProductViewStyleConfiguration.Icon: Sendable {}

extension View {
    nonisolated public func productViewStyle(_ style: some ProductViewStyle) -> some View {
        return shopSetting { $0.productStyles.append(style) }
    }
}

/// Draws a product with the style set last; a style's own `ProductView` gets the one before.
struct StyledProduct: View {
    let configuration: ProductViewStyleConfiguration
    @Environment(\.shop) private var shop

    var body: some View {
        styled.shopSetting { if !$0.productStyles.isEmpty { $0.productStyles.removeLast() } }
    }

    private var styled: AnyView {
        guard let style = shop.productStyles.last else {
            return AnyView(ProductArrangement(configuration: configuration, arrangement: .row))
        }
        return draw(style)
    }

    private func draw<Style: ProductViewStyle>(_ style: Style) -> AnyView {
        return AnyView(style.makeBody(configuration: configuration))
    }
}

@MainActor @preconcurrency public struct AutomaticProductViewStyle: ProductViewStyle {
    nonisolated public init() {}

    @MainActor @preconcurrency public func makeBody(configuration: Configuration) -> some View {
        ProductArrangement(configuration: configuration, arrangement: .row)
    }
}

@MainActor @preconcurrency public struct RegularProductViewStyle: ProductViewStyle {
    nonisolated public init() {}

    @MainActor @preconcurrency public func makeBody(configuration: Configuration) -> some View {
        ProductArrangement(configuration: configuration, arrangement: .row)
    }
}

@MainActor @preconcurrency public struct CompactProductViewStyle: ProductViewStyle {
    nonisolated public init() {}

    @MainActor @preconcurrency public func makeBody(configuration: Configuration) -> some View {
        ProductArrangement(configuration: configuration, arrangement: .small)
    }
}

@MainActor @preconcurrency public struct LargeProductViewStyle: ProductViewStyle {
    nonisolated public init() {}

    @MainActor @preconcurrency public func makeBody(configuration: Configuration) -> some View {
        ProductArrangement(configuration: configuration, arrangement: .large)
    }
}

extension AutomaticProductViewStyle: Sendable {}
extension RegularProductViewStyle: Sendable {}
extension CompactProductViewStyle: Sendable {}
extension LargeProductViewStyle: Sendable {}

extension ProductViewStyle where Self == AutomaticProductViewStyle {
    @MainActor @preconcurrency public static var automatic: AutomaticProductViewStyle {
        return AutomaticProductViewStyle()
    }
}

extension ProductViewStyle where Self == RegularProductViewStyle {
    @MainActor @preconcurrency public static var regular: RegularProductViewStyle {
        return RegularProductViewStyle()
    }
}

extension ProductViewStyle where Self == CompactProductViewStyle {
    @MainActor @preconcurrency public static var compact: CompactProductViewStyle {
        return CompactProductViewStyle()
    }
}

extension ProductViewStyle where Self == LargeProductViewStyle {
    @MainActor @preconcurrency public static var large: LargeProductViewStyle {
        return LargeProductViewStyle()
    }
}

/// The built-in looks: icon beside the texts, a small card, or a large centred one.
private struct ProductArrangement: View {
    enum Arrangement { case row, small, large }

    let configuration: ProductViewStyleConfiguration
    let arrangement: Arrangement

    var body: some View {
        if arrangement == .large {
            VStack(spacing: 12) {
                icon(side: 120)
                texts(alignment: .center)
                price
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 16)
        } else {
            HStack(spacing: 12) {
                icon(side: arrangement == .small ? 44 : 64)
                texts(alignment: .leading)
                Spacer(minLength: 8)
                price
            }
            .padding(.vertical, 8)
        }
    }

    @ViewBuilder private func icon(side: CGFloat) -> some View {
        if configuration.icon.content != nil {
            configuration.icon
                .frame(width: side, height: side)
                .clipShape(RoundedRectangle(cornerRadius: configuration.settings.hasIconBorder ? side * 0.22 : 0))
                .overlay {
                    if configuration.settings.hasIconBorder {
                        RoundedRectangle(cornerRadius: side * 0.22).stroke(Color.secondary.opacity(0.3))
                    }
                }
        }
    }

    @ViewBuilder private func texts(alignment: HorizontalAlignment) -> some View {
        VStack(alignment: alignment, spacing: 4) {
            switch configuration.state {
            case .loading:
                ProgressView()
            case .success(let product):
                Text(product.displayName).font(.headline)
                if configuration.descriptionVisibility != .hidden && arrangement != .small {
                    Text(product.description).font(.subheadline).foregroundStyle(.secondary)
                }
            default:
                Text("Product Unavailable").font(.headline).foregroundStyle(.secondary)
            }
        }
    }

    @ViewBuilder private var price: some View {
        if let product = configuration.product {
            Button(configuration.hasCurrentEntitlement ? "Purchased" : product.displayPrice) {
                configuration.purchase()
            }
            .buttonStyle(.bordered)
            .disabled(configuration.hasCurrentEntitlement)
        }
    }
}
