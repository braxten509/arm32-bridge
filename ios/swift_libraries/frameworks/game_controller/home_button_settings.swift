// What the controller's Home button does, which only an iPhone's own settings can change.
//
// Used by games that show the player how the Home button is set up.
// Uses nothing below: Android has no such settings, so asking for them fails.
//
// Main parts, in order: the manager, the settings page, and the two settings.

import Foundation

public class GCControllerHomeButtonSettingsManager {
    public typealias SystemAction = GCControllerHomeButtonSettingSystemAction
    public typealias InAppAction = GCControllerHomeButtonSettingInAppAction
    public typealias SettingCustomizationStatus = GCControllerHomeButtonSettingCustomizationStatus
    public typealias SettingsCustomizationActivity = GCControllerHomeButtonSettingsCustomizationActivity

    /// Held so that watching for changes waits, as it does when nothing changes.
    private let updates = AsyncStream<Void>.makeStream()

    @_disfavoredOverload @MainActor public init() {}

    public init(_ isolation: isolated any Actor = #isolation) {}

    deinit {
        updates.continuation.finish()
    }

    public var settingsUpdates: some AsyncSequence<(), Never> {
        updates.stream
    }

    public func openControllerHomeButtonSettings(for activity: SettingsCustomizationActivity) throws {
        throw unavailable
    }

    public var controllerHomeButtonSystemAction: (action: SystemAction, customized: SettingCustomizationStatus) {
        get throws {
            throw unavailable
        }
    }

    public var controllerHomeButtonInAppAction: (action: InAppAction, customized: SettingCustomizationStatus) {
        get throws {
            throw unavailable
        }
    }

    private var unavailable: NSError {
        NSError(
            domain: "GCControllerHomeButtonSettingsErrorDomain", code: 1,
            userInfo: [NSLocalizedDescriptionKey: "This device has no Home button settings for controllers."]
        )
    }
}
