// Offers bridged Swift values to drag sessions and the pasteboard.
//
// Used by controls that drag, drop, copy, and paste data.
// Uses Objective-C item provider classes for the bridged values.
//
// Main parts, in order: drag checks, drop loading, and pasteboard writing.

import Foundation

extension UIDragDropSession {
    @MainActor @preconcurrency public func canLoadObjects<T>(ofClass: T.Type) -> Bool
    where T: _ObjectiveCBridgeable, T._ObjectiveCType: NSItemProviderReading {
        canLoadObjects(ofClass: T._ObjectiveCType.self)
    }
}

extension UIDropSession {
    @MainActor @preconcurrency public func loadObjects<T>(
        ofClass: T.Type, completion: @escaping ([T]) -> Void
    ) -> Progress where T: _ObjectiveCBridgeable, T._ObjectiveCType: NSItemProviderReading {
        loadObjects(ofClass: T._ObjectiveCType.self) { objects in
            let values: [T] = objects.compactMap { object in
                guard let source = object as? T._ObjectiveCType else { return nil }
                var converted: T?
                guard T._conditionallyBridgeFromObjectiveC(source, result: &converted) else { return nil }
                return converted
            }
            completion(values)
        }
    }
}

extension UIPasteConfiguration {
    @MainActor @preconcurrency public convenience init<T>(forAccepting _: T.Type)
    where T: _ObjectiveCBridgeable, T._ObjectiveCType: NSItemProviderReading {
        self.init(forAccepting: T._ObjectiveCType.self)
    }

    @MainActor @preconcurrency public func addTypeIdentifiers<T>(forAccepting aClass: T.Type)
    where T: _ObjectiveCBridgeable, T._ObjectiveCType: NSItemProviderReading {
        addTypeIdentifiers(forAccepting: T._ObjectiveCType.self)
    }
}

extension UIPasteboard {
    public func setObjects<T>(_ objects: [T])
    where T: _ObjectiveCBridgeable, T._ObjectiveCType: NSItemProviderWriting {
        let bridged: [any NSItemProviderWriting] = objects.map { $0._bridgeToObjectiveC() }
        setObjects(bridged)
    }

    public func setObjects<T>(_ objects: [T], localOnly: Bool, expirationDate: Date?)
    where T: _ObjectiveCBridgeable, T._ObjectiveCType: NSItemProviderWriting {
        let bridged: [any NSItemProviderWriting] = objects.map { $0._bridgeToObjectiveC() }
        setObjects(bridged, localOnly: localOnly, expirationDate: expirationDate)
    }
}

