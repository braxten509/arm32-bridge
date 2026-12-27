// Hosts sheet, full-screen, popover, and inspector content in UIKit.
//
// Used by view modifiers that show another SwiftUI screen.
// Uses the presentation queue and UIKit sheet controllers.
//
// Main parts, in order: the presented root, controller settings, and view modifiers.

import CoreGraphics
import Foundation
import UIKit

private enum SheetKind {
    case sheet, fullScreen, inspector, popover(PopoverAttachmentAnchor, Edge.Set?)
}

private final class HostedSheetOptions {
    var options = SheetOptions()
    var changed: (() -> Void)?
    var background: AnyView?
}

private nonisolated struct HostedSheetRoot: View {
    let content: AnyView
    let settings: HostedSheetOptions
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        let shown = value.content.backgroundPreferenceValue(SheetBackgroundKey.self) { $0 }
        let outputs = make(shown, "sheet content", inputs)
        let read = {
            var options = SheetOptions()
            outputs.preference(SheetOptionsKey.self).forEach { $0(&options) }
            value.settings.options = options
            value.settings.background = outputs.preference(SheetBackgroundKey.self)
        }
        read()
        let node = inputs.node
        node.updates.watch(node) {
            read()
            value.settings.changed?()
        }
        return outputs
    }
}

@MainActor
private final class HostedSheetController: UIHostingController<HostedSheetRoot>, UISheetPresentationControllerDelegate {
    private let settings: HostedSheetOptions
    private weak var delivery: PresentationDelivery?
    private weak var owner: UIViewController?
    private var detentsByIdentifier: [UISheetPresentationController.Detent.Identifier: PresentationDetent] = [:]
    private var previousSize = ProposedViewSize.unspecified
    private var previousDetents: [PresentationDetent] = []
    private var previousEnvironment = -1

    init(content: AnyView, environment: EnvironmentValues, delivery: PresentationDelivery, owner: UIViewController) {
        let settings = HostedSheetOptions()
        self.settings = settings
        self.delivery = delivery
        self.owner = owner
        super.init(rootView: HostedSheetRoot(content: content, settings: settings))
        change(content: content, environment: environment)
        settings.changed = { [weak self] in onMain { self?.applyOptions() } }
    }

    required init?(coder: NSCoder) { return nil }

    func change(content: AnyView, environment: EnvironmentValues) {
        var surroundings = environment
        let close: () -> Void = { [weak delivery = self.delivery] in onMain { if let delivery { delivery.dismiss() } } }
        surroundings.setPresentation(
            Binding(
                get: { [weak delivery = self.delivery] in
                    onMain { PresentationMode(presented: delivery?.isPresented ?? false, close: close) }
                },
                set: { if !$0.isPresented { close() } }
            ), close: close)
        change(HostedSheetRoot(content: content, settings: settings), surroundings)
    }

    func prepare(_ kind: SheetKind, spot: Spot) {
        _ = measurePresentation(.unspecified)
        let options = settings.options
        switch kind {
        case .fullScreen:
            modalPresentationStyle = .fullScreen
        case .sheet, .inspector:
            modalPresentationStyle = .pageSheet
        case .popover(let anchor, let edges):
            modalPresentationStyle = .popover
            if let owner, let popover = popoverPresentationController {
                popover.sourceView = owner.view
                let rectangle: CGRect
                switch anchor {
                case .rect(let source): rectangle = source.anchor(spot).value(from: nil)
                case .point(let point):
                    rectangle = spot.onScreen(CGRect(
                        origin: point.point(in: CGRect(origin: .zero, size: spot.rectangle.size)),
                        size: CGSize(width: 1, height: 1)))
                }
                popover.sourceRect = owner.view.convert(rectangle, from: nil)
                popover.permittedArrowDirections = arrowDirections(edges)
            }
        }
        delivery?.adaptation = { [weak self] traits in self?.adapt(kind, traits) ?? .none }
        delivery?.shouldDismiss = { [weak self] in
            guard let options = self?.settings.options else { return true }
            return !options.disabled && options.confirmDismissal == nil
        }
        delivery?.onAttemptToDismiss = { [weak self] in
            guard let self else { return }
            self.settings.options.confirmDismissal?(self)
        }
        if case .inspector = kind, let ideal = options.inspectorIdeal {
            let width = min(options.inspectorMax ?? ideal, max(options.inspectorMin ?? 0, ideal))
            preferredContentSize = CGSize(width: width, height: measurePresentation(.unspecified).height)
        }
        applyOptions()
    }

    private func adapt(_ kind: SheetKind, _ traits: UITraitCollection) -> UIModalPresentationStyle {
        let options = settings.options
        let adaptation = traits.verticalSizeClass == .compact
            ? options.verticalAdaptation : options.horizontalAdaptation
        guard traits.horizontalSizeClass == .compact || traits.verticalSizeClass == .compact else { return .none }
        switch adaptation.kind {
        case .none, .popover: return .none
        case .sheet: return .pageSheet
        case .fullScreenCover: return .fullScreen
        case .automatic:
            if case .popover = kind { return .pageSheet }
            return .none
        }
    }

    private func applyOptions() {
        let options = settings.options
        isModalInPresentation = options.disabled || options.confirmDismissal != nil
        view.backgroundColor = settings.background == nil ? .systemBackground : .clear
        if let sizing = options.sizing {
            let available = owner?.view.bounds.size ?? UIScreen.main.bounds.size
            let context = PresentationSizingContext(
                available: ProposedViewSize(available),
                compact: traitCollection.horizontalSizeClass != .regular, previous: previousSize)
            let root = PresentationSizingRoot { self.measurePresentation($0) }
            let proposed = sizing.proposedSize(for: root, context: context)
            let preferred = proposed.replacingUnspecifiedDimensions(by: root.sizeThatFits(proposed))
            if preferredContentSize != preferred { preferredContentSize = preferred }
            previousSize = proposed
        } else if modalPresentationStyle == .popover, previousSize == .unspecified {
            preferredContentSize = measurePresentation(.unspecified)
        }
        guard let sheet = sheetPresentationController
            ?? popoverPresentationController?.adaptiveSheetPresentationController
        else { return }
        sheet.delegate = self
        sheet.preferredCornerRadius = options.cornerRadius
        sheet.prefersScrollingExpandsWhenScrolledToEdge = options.contentInteraction != .scrolls
        let visible = options.dragIndicator
        let environment = self.environment
        let maximum = owner?.view.bounds.size.height ?? UIScreen.main.bounds.size.height
        let context = PresentationDetent.Context(maxDetentValue: maximum, environment: environment)
        let ordered = options.detents.sorted {
            let first = $0.height(in: context) ?? 0
            let second = $1.height(in: context) ?? 0
            return first == second ? identifier($0).rawValue < identifier($1).rawValue : first < second
        }
        let detents = ordered.isEmpty ? [.large] : ordered
        if previousDetents != detents || previousEnvironment != environment.stamp {
            previousDetents = detents
            previousEnvironment = environment.stamp
            detentsByIdentifier = Dictionary(uniqueKeysWithValues: detents.map { (identifier($0), $0) })
            sheet.detents = detents.map { detent in
                switch detent.kind {
                case .large: return .large()
                case .medium: return .medium()
                default:
                    return .custom(identifier: identifier(detent)) { context in
                        detent.height(in: .init(maxDetentValue: context.maximumDetentValue, environment: environment))
                    }
                }
            }
        }
        sheet.prefersGrabberVisible = visible == .visible || (visible == .automatic && detents.count > 1)
        switch options.backgroundInteraction.kind {
        case .automatic, .disabled: sheet.largestUndimmedDetentIdentifier = nil
        case .enabled: sheet.largestUndimmedDetentIdentifier = detents.last.map(identifier)
        case .through(let detent): sheet.largestUndimmedDetentIdentifier = identifier(detent)
        }
        if let selected = options.selection?.wrappedValue, detents.contains(selected) {
            let key = identifier(selected)
            if sheet.selectedDetentIdentifier != key { sheet.selectedDetentIdentifier = key }
        }
    }

    private func identifier(_ detent: PresentationDetent) -> UISheetPresentationController.Detent.Identifier {
        switch detent.kind {
        case .large: return .large
        case .medium: return .medium
        case .height(let height): return .init("height-\(height)")
        case .fraction(let ratio): return .init("fraction-\(ratio)")
        case .custom(let type): return .init("custom-\(type)")
        }
    }

    func sheetPresentationControllerDidChangeSelectedDetentIdentifier(_ controller: UISheetPresentationController) {
        guard let key = controller.selectedDetentIdentifier, let detent = detentsByIdentifier[key] else { return }
        if let selection = settings.options.selection, selection.wrappedValue != detent {
            selection.wrappedValue = detent
        }
    }

    func presentationControllerShouldDismiss(_ presentationController: UIPresentationController) -> Bool {
        return delivery?.presentationControllerShouldDismiss(presentationController) ?? true
    }

    func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
        delivery?.presentationControllerDidDismiss(presentationController)
    }

    func presentationControllerDidAttemptToDismiss(_ presentationController: UIPresentationController) {
        delivery?.presentationControllerDidAttemptToDismiss(presentationController)
    }

    private func arrowDirections(_ edges: Edge.Set?) -> UIPopoverArrowDirection {
        guard let edges else { return .any }
        var directions: UIPopoverArrowDirection = []
        if edges.contains(.top) { directions.insert(.down) }
        if edges.contains(.bottom) { directions.insert(.up) }
        if edges.contains(.leading) {
            directions.insert(environment.layoutDirection == .leftToRight ? .right : .left)
        }
        if edges.contains(.trailing) {
            directions.insert(environment.layoutDirection == .leftToRight ? .left : .right)
        }
        return directions
    }
}

private nonisolated struct SheetModifier: ViewModifier {
    let kind: SheetKind
    let onDismiss: (() -> Void)?
    let content: () -> (AnyHashable, AnyView)?
    let clear: () -> Void
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let environment = inputs.environment
        let delivery = DeliveredPresentation {
            guard let (identity, content) = value.content() else { return nil }
            return PresentationRequest(
                identity: identity, clear: value.clear, onDismiss: value.onDismiss,
                build: { delivery, owner in
                    let controller = HostedSheetController(
                        content: content, environment: environment, delivery: delivery, owner: owner)
                    controller.prepare(value.kind, spot: delivery.attachment)
                    return controller
                },
                update: { controller in
                    (controller as? HostedSheetController)?.change(content: content, environment: environment)
                })
        }
        return DeliveredPresentation._makeView(modifier: _GraphValue(delivery), inputs: inputs, body: body)
    }
}

extension View {
    private nonisolated func showSheet<Content: View>(
        _ kind: SheetKind, presented: Binding<Bool>, onDismiss: (() -> Void)? = nil,
        content: @escaping () -> Content
    ) -> some View {
        return modifier(SheetModifier(
            kind: kind, onDismiss: onDismiss,
            content: { presented.wrappedValue ? (AnyHashable(true), AnyView(content())) : nil },
            clear: { presented.wrappedValue = false }))
    }

    private nonisolated func showSheet<Item: Identifiable, Content: View>(
        _ kind: SheetKind, item: Binding<Item?>, onDismiss: (() -> Void)? = nil,
        content: @escaping (Item) -> Content
    ) -> some View {
        return modifier(SheetModifier(
            kind: kind, onDismiss: onDismiss,
            content: { item.wrappedValue.map { (AnyHashable($0.id), AnyView(content($0))) } },
            clear: { item.wrappedValue = nil }))
    }

    nonisolated public func sheet<Content: View>(
        isPresented: Binding<Bool>, onDismiss: (() -> Void)? = nil, @ViewBuilder content: @escaping () -> Content
    ) -> some View {
        return showSheet(.sheet, presented: isPresented, onDismiss: onDismiss, content: content)
    }

    nonisolated public func sheet<Item: Identifiable, Content: View>(
        item: Binding<Item?>, onDismiss: (() -> Void)? = nil, @ViewBuilder content: @escaping (Item) -> Content
    ) -> some View {
        return showSheet(.sheet, item: item, onDismiss: onDismiss, content: content)
    }

    nonisolated public func fullScreenCover<Content: View>(
        isPresented: Binding<Bool>, onDismiss: (() -> Void)? = nil, @ViewBuilder content: @escaping () -> Content
    ) -> some View {
        return showSheet(.fullScreen, presented: isPresented, onDismiss: onDismiss, content: content)
    }

    nonisolated public func fullScreenCover<Item: Identifiable, Content: View>(
        item: Binding<Item?>, onDismiss: (() -> Void)? = nil, @ViewBuilder content: @escaping (Item) -> Content
    ) -> some View {
        return showSheet(.fullScreen, item: item, onDismiss: onDismiss, content: content)
    }

    nonisolated public func popover<Content: View>(
        isPresented: Binding<Bool>, attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds), arrowEdge: Edge,
        @ViewBuilder content: @escaping () -> Content
    ) -> some View {
        return popoverCore(
            isPresented: isPresented, attachmentAnchor: attachmentAnchor, arrowEdges: Edge.Set(arrowEdge),
            isDetachable: false, content: content)
    }

    nonisolated public func popover<Content: View>(
        isPresented: Binding<Bool>, attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds),
        @ViewBuilder content: @escaping () -> Content
    ) -> some View {
        return popoverCore(
            isPresented: isPresented, attachmentAnchor: attachmentAnchor, arrowEdges: nil,
            isDetachable: false, content: content)
    }

    nonisolated public func popover<Item: Identifiable, Content: View>(
        item: Binding<Item?>, attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds), arrowEdge: Edge,
        @ViewBuilder content: @escaping (Item) -> Content
    ) -> some View {
        return popoverCore(
            item: item, attachmentAnchor: attachmentAnchor, arrowEdges: Edge.Set(arrowEdge), content: content
        )
    }

    nonisolated public func popover<Item: Identifiable, Content: View>(
        item: Binding<Item?>, attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds),
        @ViewBuilder content: @escaping (Item) -> Content
    ) -> some View {
        return popoverCore(item: item, attachmentAnchor: attachmentAnchor, arrowEdges: nil, content: content)
    }

    nonisolated public func popoverCore<Content: View>(
        isPresented: Binding<Bool>, attachmentAnchor: PopoverAttachmentAnchor, arrowEdges: Edge.Set?,
        isDetachable: Bool, @ViewBuilder content: @escaping () -> Content
    ) -> some View {
        return showSheet(.popover(attachmentAnchor, arrowEdges), presented: isPresented, content: content)
    }

    nonisolated public func popoverCore<Item: Identifiable, Content: View>(
        item: Binding<Item?>, attachmentAnchor: PopoverAttachmentAnchor, arrowEdges: Edge.Set?,
        @ViewBuilder content: @escaping (Item) -> Content
    ) -> some View {
        return showSheet(.popover(attachmentAnchor, arrowEdges), item: item, content: content)
    }

    nonisolated public func inspector<Content: View>(
        isPresented: Binding<Bool>, @ViewBuilder content: () -> Content
    ) -> some View {
        let inspector = content()
        return showSheet(.inspector, presented: isPresented) { inspector }
    }
}

nonisolated public struct InspectorCommands: Commands {
    nonisolated public init() {}
    nonisolated public var body: some Commands { return EmptyCommands() }
}
