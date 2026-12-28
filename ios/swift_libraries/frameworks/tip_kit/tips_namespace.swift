// The `Tips` namespace: configuring the datastore, resetting it and testing switches.
//
// Used by apps when they start, and by every other part of TipKit.
// Uses the tip datastore.
//
// Main parts, in order: the namespace, its configuration options, then configure, reset and testing.

import Foundation
@_exported import SwiftUI
import SwiftUI

@frozen public enum Tips {}

extension Tips: @unchecked Sendable {}
extension Tips: BitwiseCopyable {}

extension Tips {
    public struct ConfigurationOption: Sendable {
        enum Setting: Sendable {
            case cloudKit(CloudKitContainer?)
            case location(DatastoreLocation)
            case frequency(DisplayFrequency)
        }

        let setting: Setting

        public struct CloudKitContainer: Equatable, Sendable {
            let name: String?

            public static var automatic: CloudKitContainer {
                CloudKitContainer(name: nil)
            }

            public static func named(_ containerName: String) -> CloudKitContainer {
                CloudKitContainer(name: containerName)
            }

            public static func == (a: CloudKitContainer, b: CloudKitContainer) -> Bool {
                a.name == b.name
            }
        }

        public static func cloudKitContainer(_ cloudKitContainer: CloudKitContainer?) -> ConfigurationOption {
            ConfigurationOption(setting: .cloudKit(cloudKitContainer))
        }

        public struct DatastoreLocation: Equatable, Sendable {
            let folder: URL?

            public static var applicationDefault: DatastoreLocation {
                DatastoreLocation(folder: nil)
            }

            public static func groupContainer(identifier: String) throws -> DatastoreLocation {
                guard let folder = FileManager.default.containerURL(
                    forSecurityApplicationGroupIdentifier: identifier)
                else { throw TipKitError.missingGroupContainerEntitlements }
                return DatastoreLocation(folder: folder.appendingPathComponent(".tipkit"))
            }

            public static func url(_ url: URL) -> DatastoreLocation {
                DatastoreLocation(folder: url)
            }

            public static func == (a: DatastoreLocation, b: DatastoreLocation) -> Bool {
                a.folder == b.folder
            }
        }

        public static func datastoreLocation(_ storeLocation: DatastoreLocation) -> ConfigurationOption {
            ConfigurationOption(setting: .location(storeLocation))
        }

        public struct DisplayFrequency: Equatable, Sendable {
            let duration: Duration
            let usesSystemFrequencyControl: Bool

            private init(seconds: Int) {
                duration = .seconds(seconds)
                usesSystemFrequencyControl = false
            }

            public static var immediate: DisplayFrequency {
                DisplayFrequency(seconds: 0)
            }

            public static var hourly: DisplayFrequency {
                DisplayFrequency(seconds: 3600)
            }

            public static var daily: DisplayFrequency {
                DisplayFrequency(seconds: 86_400)
            }

            public static var weekly: DisplayFrequency {
                DisplayFrequency(seconds: 604_800)
            }

            public static var monthly: DisplayFrequency {
                DisplayFrequency(seconds: 2_592_000)
            }

            public static func == (a: DisplayFrequency, b: DisplayFrequency) -> Bool {
                a.duration == b.duration && a.usesSystemFrequencyControl == b.usesSystemFrequencyControl
            }
        }

        public static func displayFrequency(_ displayFrequency: DisplayFrequency) -> ConfigurationOption {
            ConfigurationOption(setting: .frequency(displayFrequency))
        }
    }

    /// Sets up where tips are remembered and how often one may show. A second call changes nothing.
    public static func configure(_ configuration: [ConfigurationOption] = []) throws {
        var folder: URL?
        var frequency = ConfigurationOption.DisplayFrequency.immediate
        for option in configuration {
            switch option.setting {
            case .location(let location): folder = location.folder
            case .frequency(let chosen): frequency = chosen
            // Without an account there is nothing to keep in step across devices.
            case .cloudKit: break
            }
        }
        TipStore.shared.configure(folder: folder, frequency: frequency)
    }

    public static func resetDatastore() throws {
        try TipStore.shared.reset()
    }

    public static func showAllTipsForTesting() {
        TipStore.shared.test { $0.showAll = true }
    }

    public static func showTipsForTesting(_ tips: [any Tip.Type]) {
        let types = tips.map { ObjectIdentifier($0) }
        TipStore.shared.test { $0.shown.formUnion(types) }
    }

    public static func hideAllTipsForTesting() {
        TipStore.shared.test { $0.hideAll = true }
    }

    public static func hideTipsForTesting(_ tips: [any Tip.Type]) {
        let types = tips.map { ObjectIdentifier($0) }
        TipStore.shared.test { $0.hidden.formUnion(types) }
    }
}
