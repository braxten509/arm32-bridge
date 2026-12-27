// Builds a document launch screen from the app's title and actions.
//
// Used by the document launch initializers.
// Uses the shared document launch layout.
//
// Main parts, in order: title, background, and accessory overloads.

import Foundation

#if canImport(UniformTypeIdentifiers)
    import UniformTypeIdentifiers

    extension DocumentLaunchView {
        nonisolated public init(
            _ title: LocalizedStringKey,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(title), actions: AnyView(actions()),
                background: AnyView(Rectangle().fill(BackgroundStyle())),
                behind: nil, inFront: nil)
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: Text? = nil,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView
        )
        {
            let design = DocumentLaunchDesign(
                title: title, actions: AnyView(actions()), background: AnyView(Rectangle().fill(BackgroundStyle())),
                behind: nil, inFront: nil)
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: some StringProtocol,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(verbatim: String(title)), actions: AnyView(actions()),
                background: AnyView(Rectangle().fill(BackgroundStyle())),
                behind: nil, inFront: nil)
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: LocalizedStringKey,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder background: () -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(title), actions: AnyView(actions()), background: AnyView(background()),
                behind: nil, inFront: nil)
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: Text? = nil,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder background: () -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: title, actions: AnyView(actions()), background: AnyView(background()),
                behind: nil, inFront: nil)
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: some StringProtocol,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder background: () -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(verbatim: String(title)), actions: AnyView(actions()), background: AnyView(background()),
                behind: nil, inFront: nil)
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: LocalizedStringKey,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder background: () -> some View,
            @ViewBuilder backgroundAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(title), actions: AnyView(actions()), background: AnyView(background()),
                behind: { AnyView(backgroundAccessoryView($0)) }, inFront: nil)
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: Text? = nil,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder background: () -> some View,
            @ViewBuilder backgroundAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: title, actions: AnyView(actions()), background: AnyView(background()),
                behind: { AnyView(backgroundAccessoryView($0)) }, inFront: nil)
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: some StringProtocol,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder background: () -> some View,
            @ViewBuilder backgroundAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(verbatim: String(title)), actions: AnyView(actions()), background: AnyView(background()),
                behind: { AnyView(backgroundAccessoryView($0)) }, inFront: nil)
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: LocalizedStringKey,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder background: () -> some View,
            @ViewBuilder backgroundAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View,
            @ViewBuilder overlayAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(title), actions: AnyView(actions()), background: AnyView(background()),
                behind: { AnyView(backgroundAccessoryView($0)) }, inFront: { AnyView(overlayAccessoryView($0)) })
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: Text? = nil,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder background: () -> some View,
            @ViewBuilder backgroundAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View,
            @ViewBuilder overlayAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: title, actions: AnyView(actions()), background: AnyView(background()),
                behind: { AnyView(backgroundAccessoryView($0)) }, inFront: { AnyView(overlayAccessoryView($0)) })
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: some StringProtocol,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder background: () -> some View,
            @ViewBuilder backgroundAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View,
            @ViewBuilder overlayAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(verbatim: String(title)), actions: AnyView(actions()), background: AnyView(background()),
                behind: { AnyView(backgroundAccessoryView($0)) }, inFront: { AnyView(overlayAccessoryView($0)) })
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: LocalizedStringKey,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder background: () -> some View,
            @ViewBuilder overlayAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(title), actions: AnyView(actions()), background: AnyView(background()),
                behind: nil, inFront: { AnyView(overlayAccessoryView($0)) })
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: Text? = nil,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder background: () -> some View,
            @ViewBuilder overlayAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: title, actions: AnyView(actions()), background: AnyView(background()),
                behind: nil, inFront: { AnyView(overlayAccessoryView($0)) })
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: some StringProtocol,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder background: () -> some View,
            @ViewBuilder overlayAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(verbatim: String(title)), actions: AnyView(actions()), background: AnyView(background()),
                behind: nil, inFront: { AnyView(overlayAccessoryView($0)) })
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: LocalizedStringKey,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder backgroundAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(title), actions: AnyView(actions()),
                background: AnyView(Rectangle().fill(BackgroundStyle())),
                behind: { AnyView(backgroundAccessoryView($0)) }, inFront: nil)
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: Text? = nil,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder backgroundAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: title, actions: AnyView(actions()), background: AnyView(Rectangle().fill(BackgroundStyle())),
                behind: { AnyView(backgroundAccessoryView($0)) }, inFront: nil)
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: some StringProtocol,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder backgroundAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(verbatim: String(title)), actions: AnyView(actions()),
                background: AnyView(Rectangle().fill(BackgroundStyle())),
                behind: { AnyView(backgroundAccessoryView($0)) }, inFront: nil)
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: LocalizedStringKey,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder backgroundAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View,
            @ViewBuilder overlayAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: Text(title), actions: AnyView(actions()),
                background: AnyView(Rectangle().fill(BackgroundStyle())),
                behind: { AnyView(backgroundAccessoryView($0)) }, inFront: { AnyView(overlayAccessoryView($0)) })
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }

        nonisolated public init(
            _ title: Text? = nil,
            for contentTypes: [UTType],
            @ViewBuilder _ actions: () -> Actions,
            @ViewBuilder onDocumentOpen: @escaping (URL) -> DocumentView,
            @ViewBuilder backgroundAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View,
            @ViewBuilder overlayAccessoryView: @escaping (DocumentLaunchGeometryProxy) -> some View
        )
        {
            let design = DocumentLaunchDesign(
                title: title, actions: AnyView(actions()), background: AnyView(Rectangle().fill(BackgroundStyle())),
                behind: { AnyView(backgroundAccessoryView($0)) }, inFront: { AnyView(overlayAccessoryView($0)) })
            self.init(launch: design, types: contentTypes, open: onDocumentOpen)
        }
    }
#endif
