// Builds a document launch screen from the app's title and actions.
//
// Used by the document launch initializers.
// Uses the shared document launch layout.
//
// Main parts, in order: title, background, and accessory overloads.

import Foundation

#if canImport(UniformTypeIdentifiers)
    import UniformTypeIdentifiers

    extension DocumentGroupLaunchScene {
        nonisolated public init<B>(
            _ title: some StringProtocol,
            backgroundStyle: B = BackgroundStyle(),
            @ViewBuilder _ actions: () -> Actions = { DefaultDocumentGroupLaunchActions() },
            @ViewBuilder backgroundAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View,
            @ViewBuilder overlayAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
            where B : ShapeStyle
        {
            let design = DocumentLaunchDesign(
                title: Text(verbatim: String(title)), actions: AnyView(actions()),
                background: AnyView(Rectangle().fill(backgroundStyle)),
                behind: { AnyView(backgroundAccessoryView($0)) }, inFront: { AnyView(overlayAccessoryView($0)) })
            self.init(launch: design)
        }

        nonisolated public init<B>(
            _ title: LocalizedStringKey,
            backgroundStyle: B = BackgroundStyle(),
            @ViewBuilder _ actions: () -> Actions = { DefaultDocumentGroupLaunchActions() },
            @ViewBuilder overlayAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
            where B : ShapeStyle
        {
            let design = DocumentLaunchDesign(
                title: Text(title), actions: AnyView(actions()), background: AnyView(Rectangle().fill(backgroundStyle)),
                behind: nil, inFront: { AnyView(overlayAccessoryView($0)) })
            self.init(launch: design)
        }

        nonisolated public init<B>(
            _ title: Text? = nil,
            backgroundStyle: B = BackgroundStyle(),
            @ViewBuilder _ actions: () -> Actions = { DefaultDocumentGroupLaunchActions() },
            @ViewBuilder overlayAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
            where B : ShapeStyle
        {
            let design = DocumentLaunchDesign(
                title: title, actions: AnyView(actions()), background: AnyView(Rectangle().fill(backgroundStyle)),
                behind: nil, inFront: { AnyView(overlayAccessoryView($0)) })
            self.init(launch: design)
        }

        nonisolated public init<B>(
            _ title: some StringProtocol,
            backgroundStyle: B = BackgroundStyle(),
            @ViewBuilder _ actions: () -> Actions = { DefaultDocumentGroupLaunchActions() },
            @ViewBuilder overlayAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
            where B : ShapeStyle
        {
            let design = DocumentLaunchDesign(
                title: Text(verbatim: String(title)), actions: AnyView(actions()),
                background: AnyView(Rectangle().fill(backgroundStyle)),
                behind: nil, inFront: { AnyView(overlayAccessoryView($0)) })
            self.init(launch: design)
        }
    }
#endif
