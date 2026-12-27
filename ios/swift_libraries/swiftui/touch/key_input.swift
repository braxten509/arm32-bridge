// Delivers hardware keyboard events to the focused part of a view.
//
// Used by onKeyPress and keyboard shortcuts.
// Uses UIKit presses and the focus view's responder chain.
//
// Main parts, in order: key values, event conversion, and view modifiers.

import Foundation
import UIKit

@frozen public struct EventModifiers: OptionSet, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let capsLock = Self(rawValue: 1 << 16)
    public static let shift = Self(rawValue: 1 << 17)
    public static let control = Self(rawValue: 1 << 18)
    public static let option = Self(rawValue: 1 << 19)
    public static let command = Self(rawValue: 1 << 20)
    public static let numericPad = Self(rawValue: 1 << 21)
    public static let function = Self(rawValue: 1 << 23)
    public static let all: Self = [.capsLock, .shift, .control, .option, .command, .numericPad, .function]
}

public struct KeyEquivalent: Hashable, Sendable, ExpressibleByExtendedGraphemeClusterLiteral {
    public var character: Character
    public init(_ character: Character) { self.character = character }
    public init(extendedGraphemeClusterLiteral value: Character) { self.init(value) }

    public static let upArrow = Self("\u{f700}")
    public static let downArrow = Self("\u{f701}")
    public static let leftArrow = Self("\u{f702}")
    public static let rightArrow = Self("\u{f703}")
    public static let escape = Self("\u{1b}")
    public static let delete = Self("\u{7f}")
    public static let deleteForward = Self("\u{f728}")
    public static let home = Self("\u{f729}")
    public static let end = Self("\u{f72b}")
    public static let pageUp = Self("\u{f72c}")
    public static let pageDown = Self("\u{f72d}")
    public static let clear = Self("\u{f739}")
    public static let tab = Self("\t")
    public static let space = Self(" ")
    public static let `return` = Self("\r")
}

public struct KeyPress: Sendable, CustomDebugStringConvertible {
    public struct Phases: OptionSet, Sendable, CustomDebugStringConvertible {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }
        public static let down = Self(rawValue: 1)
        public static let `repeat` = Self(rawValue: 2)
        public static let up = Self(rawValue: 4)
        public static let all: Self = [.down, .repeat, .up]
        public var debugDescription: String { return "KeyPress.Phases(\(rawValue))" }
    }

    public enum Result: Hashable, Sendable { case handled, ignored }
    public let phase: Phases
    public let key: KeyEquivalent
    public let characters: String
    public let modifiers: EventModifiers
    public var debugDescription: String { return "KeyPress(\(key.character), \(phase.rawValue))" }
}

public struct KeyboardShortcut: Hashable, Sendable {
    public struct Localization: Hashable, Sendable {
        fileprivate let mode: Int
        var mirrors: Bool { return mode == 0 }
        public static let automatic = Self(mode: 0)
        public static let withoutMirroring = Self(mode: 1)
        public static let custom = Self(mode: 2)
    }

    public static let defaultAction = Self(.return, modifiers: [])
    public static let cancelAction = Self(.escape, modifiers: [])
    public var key: KeyEquivalent
    public var modifiers: EventModifiers
    public var localization: Localization

    public init(_ key: KeyEquivalent, modifiers: EventModifiers = .command) {
        self.init(key, modifiers: modifiers, localization: .automatic)
    }

    public init(_ key: KeyEquivalent, modifiers: EventModifiers = .command, localization: Localization) {
        self.key = key
        self.modifiers = modifiers
        self.localization = localization
    }

    public static func == (lhs: KeyboardShortcut, rhs: KeyboardShortcut) -> Bool {
        return lhs.key == rhs.key && lhs.modifiers.rawValue == rhs.modifiers.rawValue
            && lhs.localization == rhs.localization
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(key)
        hasher.combine(modifiers.rawValue)
        hasher.combine(localization)
    }

    public var hashValue: Int { return hashed(self) }
}

final class KeyInputPartsView: PartsView {
    var receive: (KeyPress) -> KeyPress.Result = { _ in .ignored }

    private func deliver(_ presses: Set<UIPress>, phase: KeyPress.Phases) -> Set<UIPress> {
        if #available(iOS 13.4, *) {
            return Set(
                presses.filter { press in
                    guard let key = press.key else { return true }
                    let equivalent: KeyEquivalent
                    switch key.keyCode.rawValue {
                    case 40: equivalent = .return
                    case 41: equivalent = .escape
                    case 42: equivalent = .delete
                    case 43: equivalent = .tab
                    case 74: equivalent = .home
                    case 75: equivalent = .pageUp
                    case 76: equivalent = .deleteForward
                    case 77: equivalent = .end
                    case 78: equivalent = .pageDown
                    case 79: equivalent = .rightArrow
                    case 80: equivalent = .leftArrow
                    case 81: equivalent = .downArrow
                    case 82: equivalent = .upArrow
                    default:
                        guard let character = key.charactersIgnoringModifiers.first else { return true }
                        equivalent = KeyEquivalent(character)
                    }
                    let value = KeyPress(
                        phase: phase, key: equivalent, characters: key.characters,
                        modifiers: .init(rawValue: Int(key.modifierFlags.rawValue)))
                    return receive(value) == .ignored
                })
        }
        return presses
    }

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        let rest = deliver(presses, phase: .down)
        if !rest.isEmpty { super.pressesBegan(rest, with: event) }
    }

    override func pressesChanged(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        let rest = deliver(presses, phase: .repeat)
        if !rest.isEmpty { super.pressesChanged(rest, with: event) }
    }

    override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        let rest = deliver(presses, phase: .up)
        if !rest.isEmpty { super.pressesEnded(rest, with: event) }
    }
}

private struct KeyInputModifier: ViewModifier {
    let receive: (KeyPress) -> KeyPress.Result
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            let view = node.kept["key input"] as? KeyInputPartsView ?? KeyInputPartsView()
            node.kept["key input"] = view
            return body(_Graph(), inputs).changing { item in
                grouped(item, inputs, "key input") { _ in view.receive = modifier.value.receive }
            }
        }
    }
}

extension View {
    nonisolated public func onKeyPress(_ key: KeyEquivalent, action: @escaping () -> KeyPress.Result) -> some View {
        return onKeyPress(key, phases: [.down, .repeat]) { _ in action() }
    }

    nonisolated public func onKeyPress(
        _ key: KeyEquivalent, phases: KeyPress.Phases, action: @escaping (KeyPress) -> KeyPress.Result
    ) -> some View {
        return onKeyPress(keys: [key], phases: phases, action: action)
    }

    nonisolated public func onKeyPress(
        keys: Set<KeyEquivalent>, phases: KeyPress.Phases = [.down, .repeat],
        action: @escaping (KeyPress) -> KeyPress.Result
    ) -> some View {
        return onKeyPress(phases: phases) { keys.contains($0.key) ? action($0) : .ignored }
    }

    nonisolated public func onKeyPress(
        characters: CharacterSet, phases: KeyPress.Phases = [.down, .repeat],
        action: @escaping (KeyPress) -> KeyPress.Result
    ) -> some View {
        return onKeyPress(phases: phases) { event in
            guard !event.characters.isEmpty, event.characters.unicodeScalars.allSatisfy(characters.contains) else {
                return .ignored
            }
            return action(event)
        }
    }

    nonisolated public func onKeyPress(
        phases: KeyPress.Phases = [.down, .repeat], action: @escaping (KeyPress) -> KeyPress.Result
    ) -> some View {
        return modifier(KeyInputModifier { phases.contains($0.phase) ? action($0) : .ignored })
    }
}
