// Sends hardware keyboard shortcuts to the frontmost matching control.
//
// Used by buttons and responder commands such as copy and paste.
// Uses SwiftUI preferences and UIKit key commands.
//
// Main parts, in order: shortcut preferences, responder dispatch, and view modifiers.

import UIKit

struct InstalledShortcut {
    let shortcut: KeyboardShortcut
    let action: @MainActor () -> Void

    func input(_ direction: LayoutDirection) -> String {
        let key = shortcut.key
        if direction == .rightToLeft && shortcut.localization.mirrors {
            if key == .leftArrow { return UIKeyCommand.inputRightArrow }
            if key == .rightArrow { return UIKeyCommand.inputLeftArrow }
        }
        switch key {
        case .leftArrow: return UIKeyCommand.inputLeftArrow
        case .rightArrow: return UIKeyCommand.inputRightArrow
        case .upArrow: return UIKeyCommand.inputUpArrow
        case .downArrow: return UIKeyCommand.inputDownArrow
        case .escape: return UIKeyCommand.inputEscape
        default: return String(key.character)
        }
    }
}

struct InstalledShortcutsKey: PreferenceKey {
    static let defaultValue: [InstalledShortcut] = []
    static func reduce(value: inout [InstalledShortcut], nextValue: () -> [InstalledShortcut]) {
        value += nextValue()
    }
}

struct ButtonShortcutKey: EnvironmentKey { static let defaultValue: KeyboardShortcut? = nil }

extension _ViewOutputs {
    func addingShortcut(_ shortcut: KeyboardShortcut, action: @escaping @MainActor () -> Void) -> Self {
        let entry = InstalledShortcut(shortcut: shortcut, action: action)
        return telling(InstalledShortcutsKey.self) { values in
            return [Kept(value: [entry])] + values
        }
    }
}

extension HostingView {
    func shortcutCommands(_ shortcuts: [InstalledShortcut]) -> [UIKeyCommand] {
        var installed = Set<String>()
        return shortcuts.compactMap { value in
            let input = value.input(direction)
            let flags = value.shortcut.modifiers.rawValue
            guard installed.insert("\(flags):\(input)").inserted else { return nil }
            return UIKeyCommand(
                input: input, modifierFlags: UIKeyModifierFlags(rawValue: numericCast(flags)),
                action: #selector(runBridgeShortcut(_:)))
        }
    }

    @objc func runBridgeShortcut(_ command: UIKeyCommand) {
        guard let entry = shortcuts().first(where: {
            $0.input(direction) == command.input
                && $0.shortcut.modifiers.rawValue == Int(command.modifierFlags.rawValue)
        }) else { return }
        updates.afterwards { entry.action() }
    }
}

extension View {
    nonisolated public func keyboardShortcut(_ shortcut: KeyboardShortcut) -> some View {
        return keyboardShortcut(Optional(shortcut))
    }

    nonisolated public func keyboardShortcut(_ shortcut: KeyboardShortcut?) -> some View {
        return environment(\.[setting: SettingKind<ButtonShortcutKey>()], shortcut)
    }

    nonisolated public func keyboardShortcut(_ key: KeyEquivalent, modifiers: EventModifiers = .command) -> some View {
        return keyboardShortcut(KeyboardShortcut(key, modifiers: modifiers))
    }

    nonisolated public func keyboardShortcut(
        _ key: KeyEquivalent, modifiers: EventModifiers = .command, localization: KeyboardShortcut.Localization
    ) -> some View {
        return keyboardShortcut(KeyboardShortcut(key, modifiers: modifiers, localization: localization))
    }
}
