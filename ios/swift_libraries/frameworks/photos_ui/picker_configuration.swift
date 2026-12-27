// How a photo picker is set up, and what can be changed while it shows.
//
// Used by games that present the picker.
// Uses the filters of this folder and the picker's Objective-C configuration.
//
// Main parts, in order: the configuration, its update, and the Objective-C forms of both.

import Foundation
import UIKit

public struct PHPickerConfiguration: Equatable, Hashable, @unchecked Sendable {
    public enum AssetRepresentationMode: Sendable {
        case automatic
        case current
        case compatible
    }

    public enum Selection: Sendable {
        case `default`
        case ordered
        case continuous
        case continuousAndOrdered
    }

    public struct Update: Equatable, Hashable, Sendable {
        public var selectionLimit: Int?
        public var minimumSelectionLimit: Int?
        private var edges: UInt?
        public var searchText: PHPickerSearchText?
        public var prompt: String?
        public var title: String?
        private var primaryButton: Int?
        private var secondaryButton: Int?
        public var containerIdentifier: String?

        public var edgesWithoutContentMargins: NSDirectionalRectEdge? {
            get { edges.map { NSDirectionalRectEdge(rawValue: $0) } }
            set { edges = newValue?.rawValue }
        }

        public var primaryButtonType: PHPickerPrimaryButtonType? {
            get { primaryButton.flatMap { PHPickerPrimaryButtonType(rawValue: $0) } }
            set { primaryButton = newValue?.rawValue }
        }

        public var secondaryButtonType: PHPickerSecondaryButtonType? {
            get { secondaryButton.flatMap { PHPickerSecondaryButtonType(rawValue: $0) } }
            set { secondaryButton = newValue?.rawValue }
        }

        public init() {}

        func makeObject() -> NSObject? {
            guard let kind = NSClassFromString("PHPickerUpdateConfiguration") as? NSObject.Type else { return nil }
            let object = kind.init()
            if let selectionLimit {
                object.setValue(NSNumber(value: selectionLimit), forKey: "selectionLimit")
            }
            if let minimumSelectionLimit {
                object.setValue(NSNumber(value: minimumSelectionLimit), forKey: "minimumSelectionLimit")
            }
            if let edges {
                object.setValue(NSNumber(value: edges), forKey: "edgesWithoutContentMargins")
            }
            if let prompt {
                object.setValue(prompt, forKey: "prompt")
            }
            if let title {
                object.setValue(title, forKey: "title")
            }
            if let primaryButton {
                object.setValue(NSNumber(value: primaryButton), forKey: "primaryButtonType")
            }
            if let secondaryButton {
                object.setValue(NSNumber(value: secondaryButton), forKey: "secondaryButtonType")
            }
            if let containerIdentifier {
                object.setValue(containerIdentifier, forKey: "containerIdentifier")
            }
            return object
        }
    }

    public var preferredAssetRepresentationMode: PHPickerConfiguration.AssetRepresentationMode = .automatic
    public var selection: PHPickerConfiguration.Selection = .default
    public var selectionLimit: Int = 1
    public var minimumSelectionLimit: Int?
    public var filter: PHPickerFilter?
    public var preselectedAssetIdentifiers: [String] = []
    public var mode: PHPickerMode = .default
    private var edges: UInt = 0
    private var capabilities: UInt = 0
    private var metadata: UInt = 0
    public var searchText: PHPickerSearchText?
    private var primaryButton: Int = 0
    private var secondaryButton: Int = 0
    public var aspectRatio: PHPickerAspectRatio?
    public var containerIdentifier: String?
    public var prompt: String?
    public var title: String?
    private var photoLibrary: PHPhotoLibrary?

    public var edgesWithoutContentMargins: NSDirectionalRectEdge {
        get { NSDirectionalRectEdge(rawValue: edges) }
        set { edges = newValue.rawValue }
    }

    public var disabledCapabilities: PHPickerCapabilities {
        get { PHPickerCapabilities(rawValue: capabilities) }
        set { capabilities = newValue.rawValue }
    }

    public var metadataOptions: PHPickerMetadataOptions {
        get { PHPickerMetadataOptions(rawValue: metadata) }
        set { metadata = newValue.rawValue }
    }

    public var primaryButtonType: PHPickerPrimaryButtonType {
        get { PHPickerPrimaryButtonType(rawValue: primaryButton)! }
        set { primaryButton = newValue.rawValue }
    }

    public var secondaryButtonType: PHPickerSecondaryButtonType {
        get { PHPickerSecondaryButtonType(rawValue: secondaryButton)! }
        set { secondaryButton = newValue.rawValue }
    }

    public init() {}

    public init(photoLibrary: PHPhotoLibrary) {
        self.photoLibrary = photoLibrary
    }

    func makeObject() -> __PHPickerConfiguration {
        let object = photoLibrary.map { __PHPickerConfiguration(photoLibrary: $0) } ?? __PHPickerConfiguration()
        let representation =
            switch preferredAssetRepresentationMode {
            case .automatic: 0
            case .current: 1
            case .compatible: 2
            }
        let picking =
            switch selection {
            case .default: 0
            case .ordered: 1
            case .continuous: 2
            case .continuousAndOrdered: 3
            }
        object.preferredAssetRepresentationMode = .init(rawValue: representation)!
        object.selection = .init(rawValue: picking)!
        object.selectionLimit = selectionLimit
        object.filter = filter?.makeObject() as? __PHPickerFilter
        object.preselectedAssetIdentifiers = preselectedAssetIdentifiers
        // Newer settings are passed only when changed, so an older picker still takes the rest.
        if let minimumSelectionLimit {
            object.setValue(NSNumber(value: minimumSelectionLimit), forKey: "minimumSelectionLimit")
        }
        if mode != .default {
            object.setValue(NSNumber(value: mode.number), forKey: "mode")
        }
        if edges != 0 {
            object.setValue(NSNumber(value: edges), forKey: "edgesWithoutContentMargins")
        }
        if capabilities != 0 {
            object.setValue(NSNumber(value: capabilities), forKey: "disabledCapabilities")
        }
        if metadata != 0 {
            object.setValue(NSNumber(value: metadata), forKey: "metadataOptions")
        }
        if primaryButton != 0 {
            object.setValue(NSNumber(value: primaryButton), forKey: "primaryButtonType")
        }
        if secondaryButton != 0 {
            object.setValue(NSNumber(value: secondaryButton), forKey: "secondaryButtonType")
        }
        if let containerIdentifier {
            object.setValue(containerIdentifier, forKey: "containerIdentifier")
        }
        if let prompt {
            object.setValue(prompt, forKey: "prompt")
        }
        if let title {
            object.setValue(title, forKey: "title")
        }
        return object
    }
}

extension PHPickerConfiguration.AssetRepresentationMode: Equatable {}
extension PHPickerConfiguration.AssetRepresentationMode: Hashable {}
extension PHPickerConfiguration.Selection: Equatable {}
extension PHPickerConfiguration.Selection: Hashable {}
