// The pieces a subscription control style is built from: the button, the picker and one of its rows.
//
// Used by the built-in control styles and by styles programs write.
// Uses the configuration of `control_configuration.swift` and the shop's settings.
//
// Main parts, in order: the button, the picker, a picker's row and its automatic label.

import Foundation
import StoreKit
import SwiftUI

@MainActor @preconcurrency public struct SubscriptionStoreButton: View {
    private let option: SubscriptionStoreControlStyleConfiguration.Option

    nonisolated public init(_ option: SubscriptionStoreControlStyleConfiguration.Option) { self.option = option }

    @MainActor @preconcurrency public var body: some View {
        PlanButton(option: option)
    }
}

extension SubscriptionStoreButton: Sendable {}

private struct PlanButton: View {
    let option: SubscriptionStoreControlStyleConfiguration.Option
    @Environment(\.shop) private var shop

    var body: some View {
        Button {
            subscribePlan(option.product, shop)
        } label: {
            VStack(spacing: 2) {
                Text(title).font(.headline)
                if shop.buttonLabel.lines == 2 || (shop.buttonLabel.lines == 0 && shop.buttonLabel.content == 0) {
                    Text(detail).font(.caption)
                }
            }
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent)
    }

    private var title: String {
        switch shop.buttonLabel.content {
        case 2: return option.product.displayName
        case 3: return option.product.displayPrice
        default: return "Subscribe"
        }
    }

    private var detail: String {
        return shop.buttonLabel.content == 3 ? option.product.displayName : option.product.displayPrice
    }
}

/// The plan chosen in a picker, for the rows to know.
private struct ChosenPlan {
    var chosen: Product.ID?
    var choose: (Product.ID) -> Void = { _ in }
}

private struct ChosenPlanKey: EnvironmentKey {
    static var defaultValue: ChosenPlan { return ChosenPlan() }
}

extension EnvironmentValues {
    fileprivate var chosenPlan: ChosenPlan {
        get { return self[ChosenPlanKey.self] }
        set { self[ChosenPlanKey.self] = newValue }
    }
}

@MainActor @preconcurrency
public struct SubscriptionStorePicker<PickerContent, ConfirmationContent>: View
where PickerContent: View, ConfirmationContent: View {
    private let options: [SubscriptionStoreControlStyleConfiguration.Option]
    private let selection: Binding<SubscriptionStoreControlStyleConfiguration.Option?>?
    private let rows: AnyView
    private let confirmation: (SubscriptionStoreControlStyleConfiguration.Option) -> ConfirmationContent

    nonisolated private init(
        options: [SubscriptionStoreControlStyleConfiguration.Option],
        selection: Binding<SubscriptionStoreControlStyleConfiguration.Option?>?, rows: AnyView,
        confirmation: @escaping (SubscriptionStoreControlStyleConfiguration.Option) -> ConfirmationContent
    ) {
        (self.options, self.selection, self.rows) = (options, selection, rows)
        self.confirmation = confirmation
    }

    @MainActor @preconcurrency public var body: some View {
        PlanPicker(options: options, selection: selection, rows: rows, confirmation: confirmation)
    }
}

extension SubscriptionStorePicker {
    nonisolated public init(
        @ViewBuilder pickerContent: () -> PickerContent,
        @ViewBuilder confirmation: @escaping (SubscriptionStoreControlStyleConfiguration.Option) -> ConfirmationContent
    ) {
        self.init(options: [], selection: nil, rows: AnyView(pickerContent()), confirmation: confirmation)
    }

    nonisolated public init(
        _ configuration: SubscriptionStoreControlStyleConfiguration,
        @ViewBuilder pickerOptionContent: @escaping (SubscriptionStoreControlStyleConfiguration.PickerOption)
            -> PickerContent,
        @ViewBuilder confirmation: @escaping (SubscriptionStoreControlStyleConfiguration.Option) -> ConfirmationContent
    ) {
        self.init(
            options: configuration.options, selection: nil,
            rows: planRows(configuration, pickerOptionContent), confirmation: confirmation)
    }

    nonisolated public init(
        selection: Binding<SubscriptionStoreControlStyleConfiguration.Option?>,
        @ViewBuilder pickerContent: () -> PickerContent,
        @ViewBuilder confirmation: @escaping (SubscriptionStoreControlStyleConfiguration.Option) -> ConfirmationContent
    ) {
        self.init(options: [], selection: selection, rows: AnyView(pickerContent()), confirmation: confirmation)
    }

    nonisolated public init(
        _ configuration: SubscriptionStoreControlStyleConfiguration,
        selection: Binding<SubscriptionStoreControlStyleConfiguration.Option?>,
        @ViewBuilder pickerOptionContent: @escaping (SubscriptionStoreControlStyleConfiguration.PickerOption)
            -> PickerContent,
        @ViewBuilder confirmation: @escaping (SubscriptionStoreControlStyleConfiguration.Option) -> ConfirmationContent
    ) {
        self.init(
            options: configuration.options, selection: selection,
            rows: planRows(configuration, pickerOptionContent), confirmation: confirmation)
    }
}

extension SubscriptionStorePicker: Sendable {}

/// One row for every plan of a configuration.
private func planRows<Row: View>(
    _ configuration: SubscriptionStoreControlStyleConfiguration,
    _ row: @escaping (SubscriptionStoreControlStyleConfiguration.PickerOption) -> Row
) -> AnyView {
    let options = configuration.options
    return AnyView(ForEach(options) { option in
        SubscriptionStorePickerOption(option) { row($0) }
    })
}

/// The rows, and below them what confirms the chosen one.
private struct PlanPicker<ConfirmationContent: View>: View {
    let options: [SubscriptionStoreControlStyleConfiguration.Option]
    let selection: Binding<SubscriptionStoreControlStyleConfiguration.Option?>?
    let rows: AnyView
    let confirmation: (SubscriptionStoreControlStyleConfiguration.Option) -> ConfirmationContent
    @State private var chosen: Product.ID?
    @Environment(\.shop) private var shop

    var body: some View {
        VStack(spacing: 10) {
            rows.environment(\.chosenPlan, ChosenPlan(chosen: current, choose: choose))
            if let option = all.first(where: { $0.id == current }) { confirmation(option) }
        }
    }

    private var all: [SubscriptionStoreControlStyleConfiguration.Option] {
        if !options.isEmpty { return options }
        return shop.plans.map { SubscriptionStoreControlStyleConfiguration.Option(product: $0, settings: shop) }
    }

    private var current: Product.ID? {
        if let selection, let option = selection.wrappedValue { return option.id }
        return chosen ?? all.first?.id
    }

    private func choose(_ id: Product.ID) {
        chosen = id
        selection?.wrappedValue = all.first { $0.id == id }
    }
}

@MainActor @preconcurrency public struct SubscriptionStorePickerOption<Label>: View where Label: View {
    private let option: SubscriptionStoreControlStyleConfiguration.Option?
    private let picker: SubscriptionStoreControlStyleConfiguration.PickerOption?
    private let label: (SubscriptionStoreControlStyleConfiguration.PickerOption) -> Label

    nonisolated private init(
        option: SubscriptionStoreControlStyleConfiguration.Option?,
        picker: SubscriptionStoreControlStyleConfiguration.PickerOption?,
        label: @escaping (SubscriptionStoreControlStyleConfiguration.PickerOption) -> Label
    ) {
        (self.option, self.picker, self.label) = (option, picker, label)
    }

    @MainActor @preconcurrency public var body: some View {
        PlanRow(product: (option?.product ?? picker?.product)!, label: label)
    }
}

extension SubscriptionStorePickerOption {
    nonisolated public init(
        _ option: SubscriptionStoreControlStyleConfiguration.Option,
        @ViewBuilder label: @escaping (SubscriptionStoreControlStyleConfiguration.PickerOption) -> Label
    ) {
        self.init(option: option, picker: nil, label: label)
    }

    nonisolated public init(_ option: SubscriptionStoreControlStyleConfiguration.Option)
    where Label == AutomaticSubscriptionStorePickerOptionLabel {
        self.init(option: option, picker: nil) { AutomaticSubscriptionStorePickerOptionLabel($0) }
    }

    nonisolated public init(_ option: SubscriptionStoreControlStyleConfiguration.PickerOption)
    where Label == AutomaticSubscriptionStorePickerOptionLabel {
        self.init(option: nil, picker: option) { AutomaticSubscriptionStorePickerOptionLabel($0) }
    }
}

extension SubscriptionStorePickerOption: Sendable {}

/// A row that can be chosen, marked when it is.
private struct PlanRow<Label: View>: View {
    let product: Product
    let label: (SubscriptionStoreControlStyleConfiguration.PickerOption) -> Label
    @Environment(\.shop) private var shop
    @Environment(\.chosenPlan) private var chosen

    var body: some View {
        let isSelected = chosen.chosen == product.id
        let option = SubscriptionStoreControlStyleConfiguration.PickerOption(
            product: product, settings: shop, isSelected: isSelected)
        Button {
            chosen.choose(product.id)
        } label: {
            HStack(spacing: 10) {
                label(option).frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
                    .foregroundStyle(isSelected ? Color.accentColor : Color.secondary)
            }
            .padding(12)
            .background { background }
        }
        .buttonStyle(.plain)
    }

    @ViewBuilder private var background: some View {
        if let own = shop.pickerItemBackground {
            own.shape.fill(own.style)
        } else {
            RoundedRectangle(cornerRadius: 12).fill(Color.secondary.opacity(0.12))
        }
    }
}

@MainActor @preconcurrency public struct AutomaticSubscriptionStorePickerOptionLabel: View {
    private let option: SubscriptionStoreControlStyleConfiguration.PickerOption

    nonisolated init(_ option: SubscriptionStoreControlStyleConfiguration.PickerOption) { self.option = option }

    @MainActor @preconcurrency public var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(option.product.displayName).font(.headline)
            Text(option.product.displayPrice).font(.subheadline)
            if option.settings.descriptionVisibility != .hidden {
                Text(option.product.description).font(.caption).foregroundStyle(.secondary)
            }
        }
    }
}

extension AutomaticSubscriptionStorePickerOptionLabel: Sendable {}
