// Converts UIKit notices into typed Foundation messages.
//
// Used by callers that observe text input changes.
// Uses NotificationCenter and the original notification payloads.
//
// Main parts, in order: messages and their observation names.

import Foundation

extension UITextField {
    public struct TextDidBeginEditingMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UITextField
        public static var name: Notification.Name { Notification.Name("UITextFieldTextDidBeginEditingNotification") }
        public var textField: UITextField

        public init(textField: UITextField) {
            self.textField = textField
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let textField = notification.object as? UITextField else { return nil }
            return Self(textField: textField)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.textField)
        }
    }

    public struct TextDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UITextField
        public static var name: Notification.Name { Notification.Name("UITextFieldTextDidChangeNotification") }
        public var textField: UITextField

        public init(textField: UITextField) {
            self.textField = textField
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let textField = notification.object as? UITextField else { return nil }
            return Self(textField: textField)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.textField)
        }
    }

    public struct TextDidEndEditingMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UITextField
        public static var name: Notification.Name { Notification.Name("UITextFieldTextDidEndEditingNotification") }
        public var reason: UITextField.DidEndEditingReason?
        public var textField: UITextField

        public init(reason: UITextField.DidEndEditingReason?, textField: UITextField) {
            self.reason = reason
            self.textField = textField
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            let reason = (
                notification.userInfo?["UITextFieldEndEditingReasonKey"] as? Int
            ).flatMap(UITextField.DidEndEditingReason.init(rawValue:))
            guard let textField = notification.object as? UITextField else { return nil }
            return Self(reason: reason, textField: textField)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            var info: [AnyHashable: Any] = [:]
            if let reason = message.reason?.rawValue { info["UITextFieldEndEditingReasonKey"] = reason }
            return Notification(name: name, object: message.textField, userInfo: info)
        }
    }
}

extension UITextView {
    public struct TextDidBeginEditingMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UITextView
        public static var name: Notification.Name { Notification.Name("UITextViewTextDidBeginEditingNotification") }
        public var textView: UITextView

        public init(textView: UITextView) {
            self.textView = textView
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let textView = notification.object as? UITextView else { return nil }
            return Self(textView: textView)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.textView)
        }
    }

    public struct TextDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UITextView
        public static var name: Notification.Name { Notification.Name("UITextViewTextDidChangeNotification") }
        public var textView: UITextView

        public init(textView: UITextView) {
            self.textView = textView
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let textView = notification.object as? UITextView else { return nil }
            return Self(textView: textView)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.textView)
        }
    }

    public struct TextDidEndEditingMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UITextView
        public static var name: Notification.Name { Notification.Name("UITextViewTextDidEndEditingNotification") }
        public var textView: UITextView

        public init(textView: UITextView) {
            self.textView = textView
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let textView = notification.object as? UITextView else { return nil }
            return Self(textView: textView)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.textView)
        }
    }
}

extension UIDocument {
    public struct StateChangedMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIDocument
        public static var name: Notification.Name { Notification.Name("UIDocumentStateChangedNotification") }
        public var document: UIDocument

        public init(document: UIDocument) {
            self.document = document
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let document = notification.object as? UIDocument else { return nil }
            return Self(document: document)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.document)
        }
    }

    public struct DidMoveToWritableLocationMessage: NotificationCenter.AsyncMessage {
        public typealias Subject = UIDocument
        public static var name: Notification.Name {
            Notification.Name("UIDocumentDidMoveToWritableLocationNotification")
        }
        public var document: UIDocument
        public var oldURL: URL

        public init(document: UIDocument, oldURL: URL) {
            self.document = document
            self.oldURL = oldURL
        }

        public static func makeMessage(_ notification: Notification) -> Self? {
            guard let document = notification.object as? UIDocument else { return nil }
            guard let oldURL = notification.userInfo?["UIDocumentDidMoveToWritableLocationOldURLKey"] as? URL
            else { return nil }
            return Self(document: document, oldURL: oldURL)
        }

        public static func makeNotification(_ message: Self) -> Notification {
            let info: [AnyHashable: Any] = [
                "UIDocumentDidMoveToWritableLocationOldURLKey": message.oldURL
            ]
            return Notification(name: name, object: message.document, userInfo: info)
        }
    }
}

extension UIPasteboard {
    public struct ChangedMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIPasteboard
        public static var name: Notification.Name { Notification.Name("UIPasteboardChangedNotification") }
        public var typesAdded: [String]
        public var typesRemoved: [String]

        public init(typesAdded: [String], typesRemoved: [String]) {
            self.typesAdded = typesAdded
            self.typesRemoved = typesRemoved
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            let typesAdded = notification.userInfo?["UIPasteboardChangedTypesAddedKey"] as? [String] ?? []
            let typesRemoved = notification.userInfo?["UIPasteboardChangedTypesRemovedKey"] as? [String] ?? []
            return Self(typesAdded: typesAdded, typesRemoved: typesRemoved)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            let info: [AnyHashable: Any] = [
                "UIPasteboardChangedTypesAddedKey": message.typesAdded,
                "UIPasteboardChangedTypesRemovedKey": message.typesRemoved
            ]
            return Notification(name: name, object: nil, userInfo: info)
        }
    }

    public struct RemovedMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIPasteboard
        public static var name: Notification.Name { Notification.Name("UIPasteboardRemovedNotification") }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UITextField.TextDidBeginEditingMessage> {
    @_alwaysEmitIntoClient public static var textDidBeginEditing:
        NotificationCenter.BaseMessageIdentifier<UITextField.TextDidBeginEditingMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UITextField.TextDidChangeMessage> {
    @_alwaysEmitIntoClient public static var textDidChange:
        NotificationCenter.BaseMessageIdentifier<UITextField.TextDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UITextField.TextDidEndEditingMessage> {
    @_alwaysEmitIntoClient public static var textDidEndEditing:
        NotificationCenter.BaseMessageIdentifier<UITextField.TextDidEndEditingMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIDocument.StateChangedMessage> {
    @_alwaysEmitIntoClient public static var stateChanged:
        NotificationCenter.BaseMessageIdentifier<UIDocument.StateChangedMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIDocument.DidMoveToWritableLocationMessage> {
    @_alwaysEmitIntoClient public static var didMoveToWritableLocation:
        NotificationCenter.BaseMessageIdentifier<UIDocument.DidMoveToWritableLocationMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIPasteboard.ChangedMessage> {
    @_alwaysEmitIntoClient public static var changed:
        NotificationCenter.BaseMessageIdentifier<UIPasteboard.ChangedMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIPasteboard.RemovedMessage> {
    @_alwaysEmitIntoClient public static var removed:
        NotificationCenter.BaseMessageIdentifier<UIPasteboard.RemovedMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UITextView.TextDidBeginEditingMessage> {
    @_alwaysEmitIntoClient public static var textDidBeginEditing:
        NotificationCenter.BaseMessageIdentifier<UITextView.TextDidBeginEditingMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UITextView.TextDidChangeMessage> {
    @_alwaysEmitIntoClient public static var textDidChange:
        NotificationCenter.BaseMessageIdentifier<UITextView.TextDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UITextView.TextDidEndEditingMessage> {
    @_alwaysEmitIntoClient public static var textDidEndEditing:
        NotificationCenter.BaseMessageIdentifier<UITextView.TextDidEndEditingMessage> { Self() }
}

