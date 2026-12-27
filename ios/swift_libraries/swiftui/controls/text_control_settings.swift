// Carries keyboard, submit, and writing settings to text controls.
//
// Used by text fields and text editors.
// Uses UIKit keyboard traits and environment settings.
//
// Main parts, in order: keyboard values, submit actions, and writing tools.

import CoreGraphics
import Foundation
import UIKit

public struct TextInputAutocapitalization: Sendable {
    let value: UITextAutocapitalizationType

    public init?(_ type: UITextAutocapitalizationType) {
        switch type {
        case .none, .words, .sentences, .allCharacters: value = type
        @unknown default: return nil
        }
    }

    public static var never: Self { return Self(.none)! }
    public static var words: Self { return Self(.words)! }
    public static var sentences: Self { return Self(.sentences)! }
    public static var characters: Self { return Self(.allCharacters)! }
}

public struct SubmitLabel: Sendable {
    let value: UIReturnKeyType
    public static var `continue`: Self { return Self(value: .continue) }
    public static var done: Self { return Self(value: .done) }
    public static var go: Self { return Self(value: .go) }
    public static var join: Self { return Self(value: .join) }
    public static var next: Self { return Self(value: .next) }
    public static var `return`: Self { return Self(value: .default) }
    public static var route: Self { return Self(value: .route) }
    public static var search: Self { return Self(value: .search) }
    public static var send: Self { return Self(value: .send) }
}

public struct SubmitTriggers: OptionSet, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let text = Self(rawValue: 1)
    public static let search = Self(rawValue: 2)
}

public struct WritingToolsBehavior: Hashable, Sendable {
    let rawValue: Int
    public static let automatic = Self(rawValue: 0)
    public static let disabled = Self(rawValue: 1)
    public static let complete = Self(rawValue: 2)
    public static let limited = Self(rawValue: 3)
}

public struct TextInputDictationActivation: Equatable, Sendable {
    let onLookOnly: Bool
    public static let onSelect = Self(onLookOnly: false)
    public static let onLook = Self(onLookOnly: true)
}

public struct TextInputDictationBehavior: Equatable, Sendable {
    private enum Kind: Equatable, Sendable { case automatic, inline(TextInputDictationActivation), prevent }
    private let kind: Kind
    public static let automatic = Self(kind: .automatic)
    public static let preventDictation = Self(kind: .prevent)
    public static func inline(activation: TextInputDictationActivation) -> Self {
        return Self(kind: .inline(activation))
    }
}

public struct TextInputFormattingControlPlacement: Sendable {
    public struct Set: OptionSet, Sendable {
        public let rawValue: UInt
        public init(rawValue: UInt) { self.rawValue = rawValue }
        public static let accessoryBar = Self(rawValue: 1)
        public static let contextMenu = Self(rawValue: 2)
        public static let inputAssistant = Self(rawValue: 4)
        public static let fontPanel = Self(rawValue: 8)
        public static let all: Self = [.accessoryBar, .contextMenu, .inputAssistant, .fontPanel]
        public static let `default`: Self = [.accessoryBar, .contextMenu, .inputAssistant]
    }
}

public struct FindContext: @unchecked Sendable {
    public var isPresented: Binding<Bool>?
    public var supportsReplace: Bool
}

struct TextControlSettings {
    var keyboard = UIKeyboardType.default
    var capitalization: TextInputAutocapitalization?
    var autocorrectionDisabled: Bool?
    var contentType: String?
    var submitLabel = SubmitLabel.return
    var submitActions: [(SubmitTriggers, () -> Void)] = []
    var writing: WritingToolsBehavior?
    var writingAffordance = Visibility.automatic
    var formatting: [TextInputFormattingControlPlacement.Set.RawValue: Visibility] = [:]
    var findDisabled = false

    func submit(_ trigger: SubmitTriggers) {
        for (triggers, action) in submitActions where !triggers.intersection(trigger).isEmpty {
            action()
        }
    }
}

private struct TextControlSetting: EnvironmentKey {
    static let defaultValue = TextControlSettings()
}

extension EnvironmentValues {
    var textControlSettings: TextControlSettings {
        get { self[TextControlSetting.self] }
        set { self[TextControlSetting.self] = newValue }
    }

    public var disableAutocorrection: Bool? {
        get { textControlSettings.autocorrectionDisabled }
        set { textControlSettings.autocorrectionDisabled = newValue }
    }

    @usableFromInline var textContentType: String? {
        get { textControlSettings.contentType }
        set { textControlSettings.contentType = newValue }
    }

    public var findContext: FindContext? { return self[EditorFindKey.self] }
    public var writingToolsBehavior: WritingToolsBehavior? { return textControlSettings.writing }
    public var _writingToolsBehavior: WritingToolsBehavior? { return writingToolsBehavior }
}

extension View {
    nonisolated public func keyboardType(_ type: UIKeyboardType) -> some View {
        return transformEnvironment(\.textControlSettings) { $0.keyboard = type }
    }

    nonisolated public func autocapitalization(_ style: UITextAutocapitalizationType) -> some View {
        return textInputAutocapitalization(TextInputAutocapitalization(style))
    }

    nonisolated public func textInputAutocapitalization(
        _ autocapitalization: TextInputAutocapitalization?
    ) -> some View {
        return transformEnvironment(\.textControlSettings) { $0.capitalization = autocapitalization }
    }

    nonisolated public func disableAutocorrection(_ disable: Bool?) -> some View {
        return environment(\.disableAutocorrection, disable)
    }

    nonisolated public func textContentType(_ textContentType: UITextContentType?) -> some View {
        return environment(\.textContentType, textContentType?.rawValue)
    }

    nonisolated public func submitLabel(_ submitLabel: SubmitLabel) -> some View {
        return transformEnvironment(\.textControlSettings) { $0.submitLabel = submitLabel }
    }

    nonisolated public func onSubmit(of triggers: SubmitTriggers = .text, _ action: @escaping () -> Void) -> some View {
        return transformEnvironment(\.textControlSettings) { $0.submitActions.append((triggers, action)) }
    }

    nonisolated public func submitScope(_ isBlocking: Bool = true) -> some View {
        return transformEnvironment(\.textControlSettings) { settings in
            if isBlocking { settings.submitActions.removeAll() }
        }
    }

    nonisolated public func writingToolsBehavior(_ behavior: WritingToolsBehavior) -> some View {
        return transformEnvironment(\.textControlSettings) { $0.writing = behavior }
    }

    nonisolated public func writingToolsAffordanceVisibility(_ visibility: Visibility) -> some View {
        return transformEnvironment(\.textControlSettings) { $0.writingAffordance = visibility }
    }

    nonisolated public func textInputFormattingControlVisibility(
        _ visibility: Visibility, for placement: TextInputFormattingControlPlacement.Set
    ) -> some View {
        return transformEnvironment(\.textControlSettings) { settings in
            for part in [
                TextInputFormattingControlPlacement.Set.accessoryBar, .contextMenu, .inputAssistant, .fontPanel
            ]
            where placement.contains(part) {
                settings.formatting[part.rawValue] = visibility
            }
        }
    }

    nonisolated public func findDisabled(_ isDisabled: Bool = true) -> some View {
        return transformEnvironment(\.textControlSettings) { $0.findDisabled = isDisabled }
    }
}
