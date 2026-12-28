// What programs may say about the photo pickers below a view.
//
// Used by programs that change how the picker looks; the presenter puts it into the configuration.
// Uses the settings of the environment.
//
// Main parts, in order: the settings, and the modifiers.

import Foundation
import SwiftUI

struct PickerSettings {
    var style: PhotosPickerStyle = .presentation
    var accessoryEdges: (visibility: Visibility, edges: Edge.Set)?
    var disabledCapabilities: PHPickerCapabilities?
    var metadataOptions: PHPickerMetadataOptions?
    var searchText: PHPickerSearchText?
    var containerIdentifier: String?
    var aspectRatio: PHPickerAspectRatio?
    var title: String?
    var prompt: String?
    var buttons: (primary: PHPickerPrimaryButtonType, secondary: PHPickerSecondaryButtonType)?
    var primaryAction: (@MainActor () -> Void)?
    var secondaryAction: (@MainActor () -> Void)?
    var staysAfterChoice = false

    func change(_ configuration: inout PHPickerConfiguration) {
        if let disabledCapabilities { configuration.disabledCapabilities = disabledCapabilities }
        if let metadataOptions { configuration.metadataOptions = metadataOptions }
        if let searchText { configuration.searchText = searchText }
        if let containerIdentifier { configuration.containerIdentifier = containerIdentifier }
        if let aspectRatio { configuration.aspectRatio = aspectRatio }
        if let title { configuration.title = title }
        if let prompt { configuration.prompt = prompt }
        if let buttons {
            configuration.primaryButtonType = buttons.primary
            configuration.secondaryButtonType = buttons.secondary
        }
        if style == .compact { configuration.mode = .compact }
    }
}

private struct PickerSettingsKey: EnvironmentKey {
    static var defaultValue: PickerSettings { return PickerSettings() }
}

extension EnvironmentValues {
    var photosPickerSettings: PickerSettings {
        get { return self[PickerSettingsKey.self] }
        set { self[PickerSettingsKey.self] = newValue }
    }
}

extension View {
    nonisolated private func pickerSetting(_ change: @escaping (inout PickerSettings) -> Void) -> some View {
        return transformEnvironment(\.photosPickerSettings) { change(&$0) }
    }

    nonisolated public func photosPickerStyle(_ style: PhotosPickerStyle) -> some View {
        return pickerSetting { $0.style = style }
    }

    nonisolated public func photosPickerAccessoryVisibility(
        _ visibility: Visibility, edges: Edge.Set = .all
    ) -> some View {
        return pickerSetting { $0.accessoryEdges = (visibility, edges) }
    }

    nonisolated public func photosPickerDisabledCapabilities(
        _ disabledCapabilities: PHPickerCapabilities
    ) -> some View {
        return pickerSetting { $0.disabledCapabilities = disabledCapabilities }
    }

    nonisolated public func photosPickerMetadataOptions(_ metadataOptions: PHPickerMetadataOptions) -> some View {
        return pickerSetting { $0.metadataOptions = metadataOptions }
    }

    nonisolated public func photosPickerSearchText(_ searchText: PHPickerSearchText?) -> some View {
        return pickerSetting { $0.searchText = searchText }
    }

    nonisolated public func photosPickerSearchText(_ searchText: String?) -> some View {
        return pickerSetting { $0.searchText = searchText.map { PHPickerSearchText($0) } }
    }

    nonisolated public func photosPickerContainerIdentifier(_ containerIdentifier: String?) -> some View {
        return pickerSetting { $0.containerIdentifier = containerIdentifier }
    }

    nonisolated public func photosPickerAspectRatio(_ aspectRatio: PHPickerAspectRatio?) -> some View {
        return pickerSetting { $0.aspectRatio = aspectRatio }
    }

    nonisolated public func photosPickerTitle(_ title: String?) -> some View {
        return pickerSetting { $0.title = title }
    }

    nonisolated public func photosPickerPrompt(_ prompt: String?) -> some View {
        return pickerSetting { $0.prompt = prompt }
    }

    nonisolated public func photosPickerButtonType(
        primary: PHPickerPrimaryButtonType, secondary: PHPickerSecondaryButtonType
    ) -> some View {
        return pickerSetting { $0.buttons = (primary, secondary) }
    }

    nonisolated public func photosPickerOnPrimaryAction(_ action: @escaping @MainActor () -> Void) -> some View {
        return pickerSetting { $0.primaryAction = action }
    }

    nonisolated public func photosPickerOnSecondaryAction(_ action: @escaping @MainActor () -> Void) -> some View {
        return pickerSetting { $0.secondaryAction = action }
    }

    nonisolated public func photosPickerAutomaticDismissDisabled(_ isDisabled: Bool = true) -> some View {
        return pickerSetting { $0.staysAfterChoice = isDisabled }
    }
}
