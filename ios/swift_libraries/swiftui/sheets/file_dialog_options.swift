// Stores the settings an app supplies for a system file dialog.
//
// Used by UIKit file pickers and file dialog modifiers.
// Uses environment values for options that apply to a group of views.
//
// Main parts, in order: file browser options, environment keys, and setters.

import Foundation

public struct FileDialogBrowserOptions: OptionSet, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let enumeratePackages = Self(rawValue: 1 << 0)
    public static let includeHiddenFiles = Self(rawValue: 1 << 1)
    public static let displayFileExtensions = Self(rawValue: 1 << 2)
}

struct FileDialogDirectoryKey: EnvironmentKey { static let defaultValue: URL? = nil }
private struct FileDialogOptionsKey: EnvironmentKey { static let defaultValue: FileDialogBrowserOptions = [] }
private struct FileDialogMessageKey: EnvironmentKey { static let defaultValue: Text? = nil }
private struct FileDialogConfirmKey: EnvironmentKey { static let defaultValue: Text? = nil }
private struct FileDialogFilenameKey: EnvironmentKey { static let defaultValue: Text? = nil }
private struct FileDialogCustomizationKey: EnvironmentKey { static let defaultValue: String? = nil }
private struct FileDialogAliasKey: EnvironmentKey { static let defaultValue = false }
#if SWIFTUI_TYPED_FOUNDATION
    private struct FileDialogEnabledKey: EnvironmentKey { static let defaultValue: Predicate<URL>? = nil }
#endif

extension View {
    nonisolated public func fileDialogDefaultDirectory(_ defaultDirectory: URL?) -> some View {
        return environment(\.[setting: SettingKind<FileDialogDirectoryKey>()], defaultDirectory)
    }

    nonisolated public func fileDialogBrowserOptions(_ options: FileDialogBrowserOptions) -> some View {
        return environment(\.[setting: SettingKind<FileDialogOptionsKey>()], options)
    }

    nonisolated public func fileDialogCustomizationID(_ id: String) -> some View {
        return environment(\.[setting: SettingKind<FileDialogCustomizationKey>()], id)
    }

    nonisolated public func fileDialogImportsUnresolvedAliases(_ imports: Bool) -> some View {
        return environment(\.[setting: SettingKind<FileDialogAliasKey>()], imports)
    }

    #if SWIFTUI_TYPED_FOUNDATION
        nonisolated public func fileDialogURLEnabled(_ predicate: Predicate<URL>) -> some View {
            return environment(\.[setting: SettingKind<FileDialogEnabledKey>()], predicate)
        }
    #endif

    nonisolated public func fileDialogMessage(_ message: Text?) -> some View {
        return environment(\.[setting: SettingKind<FileDialogMessageKey>()], message)
    }

    nonisolated public func fileDialogMessage(_ messageKey: LocalizedStringKey) -> some View {
        return fileDialogMessage(Text(messageKey))
    }

    nonisolated public func fileDialogMessage<S: StringProtocol>(_ message: S) -> some View {
        return fileDialogMessage(Text(verbatim: String(message)))
    }

    nonisolated public func fileDialogConfirmationLabel(_ label: Text?) -> some View {
        return environment(\.[setting: SettingKind<FileDialogConfirmKey>()], label)
    }

    nonisolated public func fileDialogConfirmationLabel(_ labelKey: LocalizedStringKey) -> some View {
        return fileDialogConfirmationLabel(Text(labelKey))
    }

    nonisolated public func fileDialogConfirmationLabel<S: StringProtocol>(_ label: S) -> some View {
        return fileDialogConfirmationLabel(Text(verbatim: String(label)))
    }

    nonisolated public func fileExporterFilenameLabel(_ label: Text?) -> some View {
        return environment(\.[setting: SettingKind<FileDialogFilenameKey>()], label)
    }

    nonisolated public func fileExporterFilenameLabel(_ labelKey: LocalizedStringKey) -> some View {
        return fileExporterFilenameLabel(Text(labelKey))
    }

    nonisolated public func fileExporterFilenameLabel<S: StringProtocol>(_ label: S) -> some View {
        return fileExporterFilenameLabel(Text(verbatim: String(label)))
    }
}
