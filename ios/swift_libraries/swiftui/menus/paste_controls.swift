// Receives pasteboard items through a native paste control.
//
// Used by PasteButton in forms and other views.
// Uses UIKit's paste target and item providers for typed data.
//
// Main parts, in order: public initializers, the native view, and ordered loading.

import CoreTransferable
import Dispatch
import Foundation
import UIKit
import UniformTypeIdentifiers

nonisolated public struct PasteButton: View {
    private let types: [String]
    private let receive: ([NSItemProvider]) -> Void

    public init(supportedContentTypes: [UTType], payloadAction: @escaping ([NSItemProvider]) -> Void) {
        self.init(supportedTypes: supportedContentTypes.map { $0.identifier }, payloadAction: payloadAction)
    }

    public init<Payload>(
        supportedContentTypes: [UTType], validator: @escaping ([NSItemProvider]) -> Payload?,
        payloadAction: @escaping (Payload) -> Void
    ) {
        self.init(
            supportedTypes: supportedContentTypes.map { $0.identifier }, validator: validator,
            payloadAction: payloadAction)
    }

    public init(supportedTypes: [String], payloadAction: @escaping ([NSItemProvider]) -> Void) {
        types = supportedTypes
        receive = payloadAction
    }

    public init<Payload>(
        supportedTypes: [String], validator: @escaping ([NSItemProvider]) -> Payload?,
        payloadAction: @escaping (Payload) -> Void
    ) {
        self.init(supportedTypes: supportedTypes) { providers in
            if let value = validator(providers) { payloadAction(value) }
        }
    }

    public init<Payload: Transferable>(payloadType: Payload.Type, onPaste: @escaping ([Payload]) -> Void) {
        self.init(supportedContentTypes: [.item]) { providers in
            guard !providers.isEmpty else { return }
            let batch = PasteBatch<Payload>(count: providers.count)
            for (index, provider) in providers.enumerated() {
                _ = provider.loadTransferable(type: payloadType) { result in
                    DispatchQueue.main.async {
                        batch.values[index] = try? result.get()
                        batch.remaining -= 1
                        if batch.remaining == 0 {
                            let values = batch.values.compactMap { $0 }
                            if !values.isEmpty { onPaste(values) }
                        }
                    }
                }
            }
        }
    }

    public var body: some View { return NativePasteSurface(types: types, receive: receive) }
}

private final class PasteBatch<Payload>: @unchecked Sendable {
    var values: [Payload?]
    var remaining: Int

    init(count: Int) {
        values = Array(repeating: nil, count: count)
        remaining = count
    }
}

private nonisolated struct NativePasteSurface: View {
    let types: [String]
    let receive: ([NSItemProvider]) -> Void
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            let target = node.kept["paste target"] as? PasteTarget ?? PasteTarget(frame: .zero)
            let control = node.kept["paste control"] as? UIPasteControl
                ?? UIPasteControl(configuration: UIPasteControl.Configuration())
            node.kept["paste target"] = target
            node.kept["paste control"] = control
            let types = view.value.types
            target.pasteConfiguration = UIPasteConfiguration(acceptableTypeIdentifiers: types)
            target.receive = { providers in
                let supported = providers.filter { provider in
                    types.contains { provider.hasItemConformingToTypeIdentifier($0) }
                }
                if !supported.isEmpty { view.value.receive(supported) }
            }
            control.target = target
            control.isEnabled = inputs.environment.isEnabled
            let size = control.intrinsicContentSize
            let item = Item.showing(control, inputs) { _ in
                CGSize(width: max(0, size.width), height: max(0, size.height))
            }
            return _ViewOutputs { [item] }
        }
    }
}

@MainActor
private final class PasteTarget: UIView {
    var receive: ([NSItemProvider]) -> Void = { _ in }

    override func paste(itemProviders: [NSItemProvider]) { receive(itemProviders) }
}
