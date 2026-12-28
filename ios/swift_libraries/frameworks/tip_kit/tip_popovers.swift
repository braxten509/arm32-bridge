// A tip shown in a popover over the view it is about.
//
// Used by apps' `popoverTip` modifiers.
// Uses the tip card and SwiftUI's popovers.
//
// Main parts, in order: the modifier, then the public `popoverTip` forms.

import Foundation
import SwiftUI

private struct PopoverTip: ViewModifier {
    let tip: (any Tip)?
    let isPresented: Binding<Bool>?
    let attachmentAnchor: PopoverAttachmentAnchor
    let arrowEdge: Edge?
    let action: @MainActor @Sendable (Tips.Action) -> Void
    @ObservedObject private var store = TipStore.shared

    private var shown: Binding<Bool> {
        let tip = self.tip
        let isPresented = self.isPresented
        return Binding(
            get: { tip?.status == .available && isPresented?.wrappedValue != false },
            set: { showing in
                isPresented?.wrappedValue = showing
                // Closed by a touch outside: the person has seen it.
                if !showing, let tip, tip.status == .available {
                    tip.invalidate(reason: .tipClosed)
                }
            })
    }

    func body(content: Content) -> some View {
        if let arrowEdge {
            content.popover(isPresented: shown, attachmentAnchor: attachmentAnchor, arrowEdge: arrowEdge) { card }
        } else {
            content.popover(isPresented: shown, attachmentAnchor: attachmentAnchor) { card }
        }
    }

    @ViewBuilder private var card: some View {
        if let tip {
            TipCard(tip: tip, arrowEdge: nil, anchorID: nil, inPopover: true, action: action)
                .frame(idealWidth: 320)
                .fixedSize(horizontal: false, vertical: true)
                .presentationCompactAdaptation(.popover)
                .onAppear { TipStore.shared.appeared(tip.id) }
                .onDisappear { TipStore.shared.disappeared(tip.id) }
        }
    }
}

extension View {
    @preconcurrency
    nonisolated public func popoverTip(
        _ tip: (any Tip)?, isPresented: Binding<Bool>? = nil,
        attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds), arrowEdge: Edge? = nil,
        action: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) -> some View {
        modifier(
            PopoverTip(
                tip: tip, isPresented: isPresented, attachmentAnchor: attachmentAnchor, arrowEdge: arrowEdge,
                action: action))
    }

    @preconcurrency
    nonisolated public func popoverTip(
        _ tip: (any Tip)?, isPresented: Binding<Bool>? = nil,
        attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds), arrowEdges: Edge.Set,
        action: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) -> some View {
        let edge: Edge? = arrowEdges.contains(.top)
            ? .top : (arrowEdges.contains(.bottom) ? .bottom : (arrowEdges.contains(.leading) ? .leading : nil))
        return modifier(
            PopoverTip(
                tip: tip, isPresented: isPresented, attachmentAnchor: attachmentAnchor,
                arrowEdge: arrowEdges == .all ? nil : edge ?? .trailing, action: action))
    }

    @_disfavoredOverload
    @preconcurrency
    nonisolated public func popoverTip(
        _ tip: (any Tip)?, arrowEdge: Edge? = nil,
        action: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) -> some View {
        modifier(
            PopoverTip(
                tip: tip, isPresented: nil, attachmentAnchor: .rect(.bounds), arrowEdge: arrowEdge, action: action))
    }

    @_disfavoredOverload
    @preconcurrency
    nonisolated public func popoverTip(
        _ tip: (any Tip)?, arrowEdge: Edge = .top,
        action: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) -> some View {
        modifier(
            PopoverTip(
                tip: tip, isPresented: nil, attachmentAnchor: .rect(.bounds), arrowEdge: arrowEdge, action: action))
    }

    @_disfavoredOverload
    @preconcurrency
    nonisolated public func popoverTip<Content>(
        _ tip: Content, arrowEdge: Edge = .top,
        action: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) -> some View where Content: Tip {
        modifier(
            PopoverTip(
                tip: tip, isPresented: nil, attachmentAnchor: .rect(.bounds), arrowEdge: arrowEdge, action: action))
    }

    @_disfavoredOverload
    nonisolated public func popoverTip<Content>(_ tip: Content, arrowEdge: Edge = .top) -> some View
    where Content: Tip {
        modifier(
            PopoverTip(
                tip: tip, isPresented: nil, attachmentAnchor: .rect(.bounds), arrowEdge: arrowEdge, action: { _ in }))
    }
}
