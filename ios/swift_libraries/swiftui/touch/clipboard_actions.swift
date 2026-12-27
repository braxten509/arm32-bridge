// Offers transferable values through the editing pasteboard.
//
// Used by copy, cut, and paste destinations.
// Uses UIKit item providers and the shared keyboard command routing.
//
// Main parts, in order: clipboard commands, provider conversion, and view entry points.

import CoreTransferable
import Foundation
import UIKit
import UniformTypeIdentifiers

private nonisolated struct ClipboardCommand: ViewModifier {
    let key: KeyEquivalent
    let action: @MainActor () -> Void
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let output = body(_Graph(), inputs)
        guard inputs.environment.isEnabled else { return output }
        let command = modifier.value
        return output.addingShortcut(KeyboardShortcut(command.key)) { [weak node = inputs.node] in
            guard let node, !node.isGone, !node.isAway, node.environment.isEnabled else { return }
            command.action()
        }
    }
}

@MainActor private func putOnPasteboard<Value: Transferable>(_ values: [Value]) {
    let providers = values.compactMap { value -> NSItemProvider? in
        guard !value.exportedContentTypes().isEmpty else { return nil }
        let provider = NSItemProvider()
        provider.register(value)
        return provider
    }
    if !providers.isEmpty { UIPasteboard.general.itemProviders = providers }
}

@MainActor private func receiveClipboardValues<Value: Transferable>(_ type: Value.Type) async -> [Value] {
    let providers = UIPasteboard.general.itemProviders
    var values: [Value] = []
    for provider in providers {
        let value: Value? = await withCheckedContinuation { continuation in
            _ = provider.loadTransferable(type: type) { result in
                continuation.resume(returning: try? result.get())
            }
        }
        if let value { values.append(value) }
    }
    return values
}

extension View {
    nonisolated public func copyable<Value: Transferable>(_ payload: @autoclosure @escaping () -> [Value])
        -> some View
    {
        return modifier(ClipboardCommand(key: "c") { putOnPasteboard(payload()) })
    }

    nonisolated public func cuttable<Value: Transferable>(
        for payloadType: Value.Type = Value.self, action: @escaping () -> [Value]
    ) -> some View {
        return modifier(ClipboardCommand(key: "x") { putOnPasteboard(action()) })
    }

    nonisolated public func pasteDestination<Value: Transferable>(
        for payloadType: Value.Type, action: @escaping ([Value]) -> Void,
        validator: @escaping ([Value]) -> [Value] = { $0 }
    ) -> some View {
        return modifier(ClipboardCommand(key: "v") {
            Task { @MainActor in
                let accepted = validator(await receiveClipboardValues(payloadType))
                if !accepted.isEmpty { action(accepted) }
            }
        })
    }
}

extension Color: Transferable {
    public static var transferRepresentation: some TransferRepresentation {
        DataRepresentation<Self>(contentType: UTType(importedAs: "com.apple.uikit.color", conformingTo: .data)) {
            color in
            let value = color.provider.uiColor(EnvironmentValues())
            return try NSKeyedArchiver.archivedData(withRootObject: value, requiringSecureCoding: true)
        } importing: { data in
            guard let color = try NSKeyedUnarchiver.unarchivedObject(ofClass: UIColor.self, from: data) else {
                throw CocoaError(.coderReadCorrupt)
            }
            return Self(uiColor: color)
        }
    }
}
