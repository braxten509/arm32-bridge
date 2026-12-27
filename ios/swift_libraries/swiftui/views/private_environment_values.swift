// Holds the settings that programs read under underscored or newer names.
//
// Used by programs that read these settings of the environment.
// Uses the settings, shortcuts and line heights that the public modifiers set.
//
// Main parts, in order: device variant, keys, and the settings.

import CoreGraphics
@_spi(GameBridge) import CoreText
import Foundation
import UIKit

public enum _DeviceVariant: Hashable, Sendable {
    case compact
    case regular
    case h394
    case h448
}

private struct DeviceVariantKey: EnvironmentKey { static let defaultValue = _DeviceVariant.regular }
private struct VibrantStylingKey: EnvironmentKey { static let defaultValue = false }
private struct UndoManagerKey: EnvironmentKey {
    static var defaultValue: UndoManager? { return onMain { UIApplication.shared.windows.first?.undoManager } }
}
#if canImport(UniformTypeIdentifiers)
    private struct DocumentSettingKey: EnvironmentKey {
        static var defaultValue: DocumentConfiguration? { return nil }
    }
#endif

extension EnvironmentValues {
    public var _deviceVariant: _DeviceVariant {
        get { return self[DeviceVariantKey.self] }
        set { self[DeviceVariantKey.self] = newValue }
    }
    public var _appearsActive: Bool { return appearsActive }
    public var _colorSchemeContrast: ColorSchemeContrast { return colorSchemeContrast }
    public var _useVibrantStyling: Bool { return self[VibrantStylingKey.self] }
    public var _lineHeightMultiple: CGFloat {
        if case let .multiple(factor)? = lineHeight?.rule { return factor }
        return 1
    }
    public var lineHeight: AttributedString.LineHeight? {
        get { return self[ViewLineHeightKey.self] }
        set { self[ViewLineHeightKey.self] = newValue }
    }
    @preconcurrency @MainActor
    public var _openURL: OpenURLAction { return openURL }
    @preconcurrency @MainActor
    public var _openSensitiveURL: OpenURLAction { return openURL }
    public var isUserAuthenticationEnabled: Bool { return false }
    public var keyboardShortcut: KeyboardShortcut? { return self[ButtonShortcutKey.self] }
    public var undoManager: UndoManager? { return self[UndoManagerKey.self] }
    #if canImport(UniformTypeIdentifiers)
        public var documentConfiguration: DocumentConfiguration? { return self[DocumentSettingKey.self] }
    #endif
}
