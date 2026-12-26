// Shows the app's title and actions before a document opens.
//
// Used by document launch views and launch scenes.
// Uses the system file picker and the document group's creation action.
//
// Main parts, in order: launch settings, launch view, and default actions.

import Foundation
import CoreGraphics

#if canImport(UniformTypeIdentifiers)
    import UniformTypeIdentifiers

    public struct DocumentLaunchGeometryProxy {
        public var frame: CGRect
        public var titleViewFrame: CGRect
    }

    nonisolated struct DocumentLaunchDesign {
        let title: Text?
        let actions: AnyView
        let background: AnyView
        let behind: ((DocumentLaunchGeometryProxy) -> AnyView)?
        let inFront: ((DocumentLaunchGeometryProxy) -> AnyView)?
    }

    private struct BrowseFromLaunchKey: EnvironmentKey { static let defaultValue: (() -> Void)? = nil }
    struct CreateFromLaunchKey: EnvironmentKey {
        static let defaultValue: ((UTType?, DocumentCreationSource?, URL?) -> Void)? = nil
    }

    nonisolated public struct DocumentGroupLaunchScene<Actions: View>: Scene {
        let design: DocumentLaunchDesign

        nonisolated init(launch design: DocumentLaunchDesign) { self.design = design }

        nonisolated public var body: some Scene { return DocumentLaunchRegistration(design: design) }
    }

    private nonisolated struct DocumentLaunchRegistration: Scene {
        let design: DocumentLaunchDesign
        typealias Body = Never

        nonisolated static func _makeScene(scene: _GraphValue<Self>, inputs: _SceneInputs) -> _SceneOutputs {
            onMain { RunningApp.current?.documentLaunchDesign.write(scene.value.design, Transaction()) }
            return _SceneOutputs()
        }
    }

    nonisolated public struct DocumentLaunchView<Actions: View, DocumentView: View>: View {
        let design: DocumentLaunchDesign
        let contentTypes: [UTType]
        let open: (URL) -> DocumentView

        nonisolated init(launch design: DocumentLaunchDesign, types: [UTType], open: @escaping (URL) -> DocumentView) {
            self.design = design
            contentTypes = types
            self.open = open
        }

        nonisolated public var body: some View {
            return DocumentLaunchScreen(design: design, types: contentTypes, open: open)
        }
    }

    nonisolated struct DocumentLaunchScreen<Opened: View>: View {
        let design: DocumentLaunchDesign
        let types: [UTType]
        let open: (URL) -> Opened

        @State private var isBrowsing = false
        @State private var pickerError: String?
        @State private var opened: URL?
        @State private var titleFrame = CGRect.zero

        var body: some View {
            if let opened {
                open(opened)
            } else {
                GeometryReader { geometry in
                    let dimensions = DocumentLaunchGeometryProxy(
                        frame: geometry.frame(in: .local), titleViewFrame: titleFrame)
                    ZStack {
                        design.background.ignoresSafeArea()
                        design.behind?(dimensions)
                        VStack(spacing: 24) {
                            Spacer()
                            title
                            Spacer()
                            design.actions
                                .environment(\.[setting: SettingKind<BrowseFromLaunchKey>()], { isBrowsing = true })
                        }
                        .padding()
                        design.inFront?(dimensions)
                    }
                    .onPreferenceChange(DocumentLaunchTitleFrame.self) { titleFrame = $0 }
                }
                .fileImporter(isPresented: $isBrowsing, allowedContentTypes: types) { result in
                    switch result {
                    case .success(let url): opened = url
                    case .failure(let error): pickerError = error.localizedDescription
                    }
                }
                .onOpenURL { opened = $0 }
                .alert(
                    Text("Could Not Open Document"),
                    isPresented: Binding(
                        get: { pickerError != nil },
                        set: { if !$0 { pickerError = nil } })
                ) {
                    Button("OK") { pickerError = nil }
                } message: {
                    Text(verbatim: pickerError ?? "")
                }
            }
        }

        private var title: some View {
            return (design.title ?? Text(verbatim: applicationName))
                .font(.largeTitle.bold())
                .multilineTextAlignment(.center)
                .background {
                    GeometryReader { geometry in
                        Color.clear.preference(
                            key: DocumentLaunchTitleFrame.self, value: geometry.frame(in: .global))
                    }
                }
        }

        private var applicationName: String {
            return Bundle.main.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String
                ?? Bundle.main.object(forInfoDictionaryKey: "CFBundleName") as? String ?? ""
        }
    }

    private struct DocumentLaunchTitleFrame: PreferenceKey {
        static let defaultValue = CGRect.zero
        static func reduce(value: inout CGRect, nextValue: () -> CGRect) { value = nextValue() }
    }

    nonisolated public struct DefaultDocumentGroupLaunchActions: View {
        nonisolated public init() {}
        nonisolated public var body: some View { return StandardDocumentLaunchActions() }
    }

    private nonisolated struct StandardDocumentLaunchActions: View {
        @Environment(\.[setting: SettingKind<BrowseFromLaunchKey>()]) private var browse
        @Environment(\.[setting: SettingKind<CreateFromLaunchKey>()]) private var create

        var body: some View {
            VStack(spacing: 12) {
                if create != nil { NewDocumentButton() }
                if let browse { Button("Browse") { browse() } }
            }
        }
    }
#endif
