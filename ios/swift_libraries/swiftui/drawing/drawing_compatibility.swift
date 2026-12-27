// Connects older drawing entry points to the current view operations.
//
// Used by programs built against older shape and presentation modifiers.
// Uses shape placement and full-screen presentation.
//
// Main parts, in order: named border shapes and view modifiers.

import CoreGraphics

extension Shape where Self == ButtonBorderShape {
    public static var buttonBorder: ButtonBorderShape { return .automatic }
}

extension Shape where Self == TextInputBorderShape {
    public static var textInputBorder: TextInputBorderShape { return .automatic }
}

extension View {
    nonisolated public func safeAreaBar<Content: View>(
        edge: VerticalEdge, alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil,
        @ViewBuilder content: () -> Content
    ) -> some View {
        return safeAreaInset(edge: edge, alignment: alignment, spacing: spacing, content: content)
    }

    nonisolated public func safeAreaBar<Content: View>(
        edge: HorizontalEdge, alignment: VerticalAlignment = .center, spacing: CGFloat? = nil,
        @ViewBuilder content: () -> Content
    ) -> some View {
        return safeAreaInset(edge: edge, alignment: alignment, spacing: spacing, content: content)
    }

    public func _containerShape<Bounds: InsettableShape>(_ shape: Bounds) -> some View {
        return containerShape(shape)
    }

    public func _cover<Content: View>(
        isPresented: Binding<Bool>, onDismiss: (() -> Void)? = nil,
        @ViewBuilder content: @escaping () -> Content
    ) -> some View {
        return fullScreenCover(isPresented: isPresented, onDismiss: onDismiss, content: content)
    }

    public func _cover<Item: Identifiable, Content: View>(
        item: Binding<Item?>, onDismiss: (() -> Void)? = nil,
        @ViewBuilder content: @escaping (Item) -> Content
    ) -> some View {
        return fullScreenCover(item: item, onDismiss: onDismiss, content: content)
    }
}
