// Where and how a container keeps its data.
//
// Used by apps and the model container.
// Uses Foundation's folders, including an app group's shared one.
//
// Main parts, in order: the configuration, its iCloud and group settings, the file's place, and the store protocol.

import Foundation

public struct ModelConfiguration: Identifiable, Hashable {
    public let url: URL
    public let name: String
    public let groupAppContainerIdentifier: String?
    public let cloudKitContainerIdentifier: String?
    public let groupContainer: ModelConfiguration.GroupContainer
    public let cloudKitDatabase: ModelConfiguration.CloudKitDatabase
    public var schema: Schema?
    public let allowsSave: Bool
    public let isStoredInMemoryOnly: Bool

    /// iCloud settings are taken and kept; there is no iCloud here, so data stays on the phone.
    public struct CloudKitDatabase {
        let _automatic: Bool
        let _none: Bool
        let _privateDBName: String?

        public static var automatic: CloudKitDatabase {
            CloudKitDatabase(_automatic: true, _none: false, _privateDBName: nil)
        }

        public static var none: CloudKitDatabase {
            CloudKitDatabase(_automatic: false, _none: true, _privateDBName: nil)
        }

        public static func `private`(_ privateDBName: String) -> CloudKitDatabase {
            CloudKitDatabase(_automatic: false, _none: false, _privateDBName: privateDBName)
        }
    }

    public struct GroupContainer {
        let _automatic: Bool
        let _none: Bool
        let _identifier: String?

        public static var automatic: GroupContainer {
            GroupContainer(_automatic: true, _none: false, _identifier: nil)
        }

        public static var none: GroupContainer {
            GroupContainer(_automatic: false, _none: true, _identifier: nil)
        }

        public static func identifier(_ groupName: String) -> GroupContainer {
            GroupContainer(_automatic: false, _none: false, _identifier: groupName)
        }
    }

    private static let defaultName = "default"

    public init(isStoredInMemoryOnly: Bool = false) {
        self.init(nil, schema: nil, isStoredInMemoryOnly: isStoredInMemoryOnly)
    }

    public init(for forTypes: any PersistentModel.Type..., isStoredInMemoryOnly: Bool = false) {
        self.init(nil, schema: Schema(forTypes), isStoredInMemoryOnly: isStoredInMemoryOnly)
    }

    public init(
        _ name: String? = nil, schema: Schema? = nil, isStoredInMemoryOnly: Bool = false, allowsSave: Bool = true,
        groupContainer: ModelConfiguration.GroupContainer = .automatic,
        cloudKitDatabase: ModelConfiguration.CloudKitDatabase = .automatic
    ) {
        self.name = name ?? Self.defaultName
        self.schema = schema
        self.isStoredInMemoryOnly = isStoredInMemoryOnly
        self.allowsSave = allowsSave
        self.groupContainer = groupContainer
        self.cloudKitDatabase = cloudKitDatabase
        groupAppContainerIdentifier = groupContainer._identifier
        cloudKitContainerIdentifier = cloudKitDatabase._privateDBName
        url = isStoredInMemoryOnly
            ? URL(fileURLWithPath: "/dev/null")
            : Self.folder(group: groupContainer._identifier).appendingPathComponent("\(self.name).store")
    }

    public init(
        _ name: String? = nil, schema: Schema? = nil, url: URL, allowsSave: Bool = true,
        cloudKitDatabase: ModelConfiguration.CloudKitDatabase = .automatic
    ) {
        self.name = name ?? Self.defaultName
        self.schema = schema
        isStoredInMemoryOnly = false
        self.allowsSave = allowsSave
        groupContainer = .none
        self.cloudKitDatabase = cloudKitDatabase
        groupAppContainerIdentifier = nil
        cloudKitContainerIdentifier = cloudKitDatabase._privateDBName
        self.url = url
    }

    private static func folder(group: String?) -> URL {
        let files = FileManager.default
        if let group, let shared = files.containerURL(forSecurityApplicationGroupIdentifier: group) {
            return shared.appendingPathComponent("Library/Application Support", isDirectory: true)
        }
        return files.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
    }

    public var id: URL { url }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(url)
        hasher.combine(name)
    }

    public static func == (lhs: ModelConfiguration, rhs: ModelConfiguration) -> Bool {
        lhs.url == rhs.url && lhs.name == rhs.name
    }

    public typealias ID = URL

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}

extension ModelConfiguration: CustomDebugStringConvertible {
    public var debugDescription: String {
        [
            "ModelConfiguration", "name: \(name)", "url: \(url.absoluteString)", "allowsSave: \(allowsSave)",
            "isStoredInMemoryOnly: \(isStoredInMemoryOnly)", "cloudKitDatabase: \(cloudKitDatabase)",
            "cloudKitContainerIdentifier: \(cloudKitContainerIdentifier ?? "nil")",
            "groupContainer: \(groupContainer)",
            "groupAppContainerIdentifier: \(groupAppContainerIdentifier ?? "nil")",
        ].joined(separator: "\n")
    }
}

extension ModelConfiguration: DataStoreConfiguration {
    public typealias Store = DefaultStore

    /// The name makes the file's name.
    public func validate() throws {
        if name.utf8.count > 250 { throw SwiftDataError.configurationFileNameTooLong }
        if name.contains("/") || name.contains("\0") {
            throw SwiftDataError.configurationFileNameContainsInvalidCharacters
        }
    }
}

extension ModelConfiguration: Sendable {}

extension ModelConfiguration.GroupContainer: Sendable {}

extension ModelConfiguration.CloudKitDatabase: Sendable {}
