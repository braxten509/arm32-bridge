// Lists the previews that a preview provider declares, with what each one asks for.
//
// Used by programs that read a provider's previews.
// Uses the view engine off screen, and the preview traits of each view.
//
// Main parts, in order: preview records, listing them, one preview's view, and the other preview names.

import DeveloperToolsSupport
import UIKit

public struct _Preview {
    public let id: Int
    public let contentType: String
    private let shown: PreviewPart
    private let part: Item

    fileprivate init(id: Int, contentType: String, shown: PreviewPart, part: Item) {
        (self.id, self.contentType, self.shown, self.part) = (id, contentType, shown, part)
    }

    public var content: AnyView { return AnyView(shown) }
    public var context: (any PreviewContext)? { return part.trait(PreviewContextTraitKey.self) }
    public var displayName: String? { return part.trait(PreviewDisplayNameTraitKey.self) }
    public var device: PreviewDevice? { return part.trait(PreviewDeviceTraitKey.self) }
    public var layout: PreviewLayout { return part.trait(PreviewLayoutTraitKey.self) }
    public var interfaceOrientation: InterfaceOrientation {
        return part.trait(PreviewInterfaceOrientationTraitKey.self)
    }
    public var colorScheme: ColorScheme? { return part.trait(PreviewColorSchemeTraitKey.self) }
}

extension _PreviewProvider {
    public static var _allPreviews: [_Preview] {
        guard let view = _previews as? any View else { return [] }
        return previewRecords(of: view)
    }
}

/// One record for each view that stands on its own among the provider's views.
@MainActor
private func previewRecords<Content: View>(of content: Content) -> [_Preview] {
    let host = HostingView(frame: .zero)
    let node = Node(updates: host.updates, parent: nil, kind: Content.self)
    defer { node.end() }
    var inputs = _ViewInputs(node: node, environment: EnvironmentValues())
    inputs.around.isListed = true
    let parts = make(content, 0, inputs).items()
    let whole = AnyView(content)
    return parts.enumerated().map { number, part in
        _Preview(
            id: number, contentType: String(describing: Content.self),
            shown: PreviewPart(content: whole, number: number), part: part)
    }
}

/// Shows only one of the views that the provider declares.
private nonisolated struct PreviewPart: View {
    let content: AnyView
    let number: Int
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let number = view.value.number
        var inside = inputs
        inside.around.isListed = true
        return make(view.value.content, "previews", inside).gathering { items in
            return items.indices.contains(number) ? [items[number]] : []
        }
    }
}

public struct _Previewable {
    public init() {}
}

public protocol _PreviewProviderLocator {
    static var previewProviders: [any _PreviewProvider.Type] { get }
}
