// Passes appearance and sizing settings to the presented controller.
//
// Used by view modifiers inside a sheet or popover.
// Uses preferences to read settings from the displayed content.
//
// Main parts, in order: option values, preference keys, and view modifiers.

import CoreGraphics
import UIKit

struct SheetOptions {
    var detents: Set<PresentationDetent> = [.large]
    var selection: Binding<PresentationDetent>?
    var cornerRadius: CGFloat?
    var disabled = false
    var confirmDismissal: (@MainActor (UIViewController) -> Void)?
    var horizontalAdaptation = PresentationAdaptation.automatic
    var verticalAdaptation = PresentationAdaptation.automatic
    var backgroundInteraction = PresentationBackgroundInteraction.automatic
    var contentInteraction = PresentationContentInteraction.automatic
    var placement = PresentationPlacement.automatic
    var sizing: (any PresentationSizing)?
    var inspectorMin: CGFloat?
    var inspectorIdeal: CGFloat?
    var inspectorMax: CGFloat?
    var dragIndicator = Visibility.automatic
}

struct SheetOptionsKey: PreferenceKey {
    static let defaultValue: [(inout SheetOptions) -> Void] = []
    static func reduce(value: inout Value, nextValue: () -> Value) { value.append(contentsOf: nextValue()) }
}

struct SheetBackgroundKey: PreferenceKey {
    static let defaultValue: AnyView? = nil
    static func reduce(value: inout AnyView?, nextValue: () -> AnyView?) { value = nextValue() ?? value }
}

private nonisolated struct WriteSheetOption: ViewModifier {
    let change: (inout SheetOptions) -> Void
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let change = Kept(value: [modifier.value.change])
        return body(_Graph(), inputs).telling(SheetOptionsKey.self) { $0 + [change] }
    }
}

extension View {
    nonisolated func sheetOption(_ change: @escaping (inout SheetOptions) -> Void) -> some View {
        return modifier(WriteSheetOption(change: change))
    }

    nonisolated public func presentationDetents(_ detents: Set<PresentationDetent>) -> some View {
        return sheetOption { $0.detents = detents }
    }

    nonisolated public func presentationDetents(
        _ detents: Set<PresentationDetent>, selection: Binding<PresentationDetent>
    ) -> some View {
        return sheetOption { options in
            options.detents = detents
            options.selection = selection
        }
    }

    nonisolated public func presentationCornerRadius(_ cornerRadius: CGFloat?) -> some View {
        return sheetOption { $0.cornerRadius = cornerRadius }
    }

    nonisolated public func interactiveDismissDisabled(_ isDisabled: Bool = true) -> some View {
        return sheetOption { $0.disabled = isDisabled }
    }

    nonisolated public func presentationCompactAdaptation(_ adaptation: PresentationAdaptation) -> some View {
        return presentationCompactAdaptation(horizontal: adaptation, vertical: adaptation)
    }

    nonisolated public func presentationCompactAdaptation(
        horizontal horizontalAdaptation: PresentationAdaptation, vertical verticalAdaptation: PresentationAdaptation
    ) -> some View {
        return sheetOption { options in
            options.horizontalAdaptation = horizontalAdaptation
            options.verticalAdaptation = verticalAdaptation
        }
    }

    nonisolated public func presentationBackgroundInteraction(_ interaction: PresentationBackgroundInteraction)
        -> some View
    {
        return sheetOption { $0.backgroundInteraction = interaction }
    }

    nonisolated public func presentationContentInteraction(_ behavior: PresentationContentInteraction) -> some View {
        return sheetOption { $0.contentInteraction = behavior }
    }

    nonisolated public func presentationPlacement(_ placement: PresentationPlacement) -> some View {
        return sheetOption { $0.placement = placement }
    }

    nonisolated public func presentationSizing(_ sizing: some PresentationSizing) -> some View {
        return sheetOption { $0.sizing = sizing }
    }

    nonisolated public func presentationBackground<S: ShapeStyle>(_ style: S) -> some View {
        return preference(key: SheetBackgroundKey.self, value: AnyView(Rectangle().fill(style).ignoresSafeArea()))
    }

    nonisolated public func presentationBackground<V: View>(
        alignment: Alignment = .center, @ViewBuilder content: () -> V
    ) -> some View {
        let background = content().frame(maxWidth: .infinity, maxHeight: .infinity, alignment: alignment)
        return preference(key: SheetBackgroundKey.self, value: AnyView(background.ignoresSafeArea()))
    }

    nonisolated public func inspectorColumnWidth(_ width: CGFloat) -> some View {
        return inspectorColumnWidth(min: width, ideal: width, max: width)
    }

    nonisolated public func inspectorColumnWidth(
        min: CGFloat? = nil, ideal: CGFloat, max: CGFloat? = nil
    ) -> some View {
        return sheetOption { options in
            options.inspectorMin = min
            options.inspectorIdeal = ideal
            options.inspectorMax = max
        }
    }
}
