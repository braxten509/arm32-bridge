// How intents, their values and their answers are shown and spoken.
//
// Used by apps to name their intents and entities, and by the parameters and shortcuts beside this file.
// Uses Foundation's localized texts.
//
// Main parts, in order: the naming protocols, type and instance representations with their pictures, descriptions,
// and spoken dialogs.

import Foundation

public protocol PersistentlyIdentifiable {
    static var persistentIdentifier: String { get }
}

extension PersistentlyIdentifiable {
    public static var persistentIdentifier: String { String(describing: Self.self) }
}

public protocol TypeDisplayRepresentable {
    static var typeDisplayRepresentation: TypeDisplayRepresentation { get }
}

public protocol InstanceDisplayRepresentable: CustomLocalizedStringResourceConvertible {
    var displayRepresentation: DisplayRepresentation { get }
}

public protocol DisplayRepresentable: InstanceDisplayRepresentable, TypeDisplayRepresentable {}

public protocol CaseDisplayRepresentable: CustomLocalizedStringResourceConvertible, CaseIterable, Hashable {
    static var caseDisplayRepresentations: [Self: DisplayRepresentation] { get }
}

public protocol StaticDisplayRepresentable: CaseDisplayRepresentable, TypeDisplayRepresentable {}

public protocol AppValue: PersistentlyIdentifiable, TypeDisplayRepresentable, _IntentValue, Sendable {}

extension InstanceDisplayRepresentable {
    public var localizedStringResource: LocalizedStringResource { displayRepresentation.title }
}

extension CaseDisplayRepresentable {
    public var localizedStringResource: LocalizedStringResource {
        // Apple's stops the program for a case without an entry, with this message.
        guard let shown = Self.caseDisplayRepresentations[self] else {
            fatalError("a caseDisplayRepresentations entry for AppEnum case \(self) was not found.")
        }
        return shown.title
    }
}

extension CaseDisplayRepresentable where Self: InstanceDisplayRepresentable {
    public var localizedStringResource: LocalizedStringResource { displayRepresentation.title }
}

public struct TypeDisplayRepresentation: ExpressibleByStringLiteral {
    public var name: LocalizedStringResource
    public var numericFormat: LocalizedStringResource?
    public var synonyms: [LocalizedStringResource]

    public init(name: LocalizedStringResource, numericFormat: LocalizedStringResource? = nil) {
        self.init(name: name, numericFormat: numericFormat, synonyms: [])
    }

    public init(
        name: LocalizedStringResource, numericFormat: LocalizedStringResource? = nil,
        synonyms: [LocalizedStringResource] = []
    ) {
        self.name = name
        self.numericFormat = numericFormat
        self.synonyms = synonyms
    }

    public init(stringLiteral value: String) {
        self.init(name: LocalizedStringResource(stringLiteral: value))
    }
}

extension TypeDisplayRepresentation: @unchecked Sendable {}

public struct DisplayRepresentation: ExpressibleByStringLiteral, Equatable {
    public var title: LocalizedStringResource
    public var subtitle: LocalizedStringResource?
    public var image: DisplayRepresentation.Image?
    public var synonyms: [LocalizedStringResource]

    public init(
        title: LocalizedStringResource, subtitle: LocalizedStringResource? = nil,
        image: DisplayRepresentation.Image? = nil
    ) {
        self.init(title: title, subtitle: subtitle, image: image, synonyms: [])
    }

    public init(
        title: LocalizedStringResource, subtitle: LocalizedStringResource? = nil,
        image: DisplayRepresentation.Image? = nil, synonyms: [LocalizedStringResource] = []
    ) {
        self.title = title
        self.subtitle = subtitle
        self.image = image
        self.synonyms = synonyms
    }

    // The picture made later is only for the system's lists, which this phone doesn't show.
    public init(
        title: LocalizedStringResource, subtitle: LocalizedStringResource? = nil,
        synonyms: [LocalizedStringResource] = [],
        image: @escaping @Sendable () async throws -> DisplayRepresentation.Image?
    ) {
        self.init(title: title, subtitle: subtitle, image: nil, synonyms: synonyms)
    }

    public init(stringLiteral value: String) {
        self.init(title: LocalizedStringResource(stringLiteral: value))
    }

    public static func == (a: DisplayRepresentation, b: DisplayRepresentation) -> Bool {
        a.title == b.title && a.subtitle == b.subtitle && a.image == b.image && a.synonyms == b.synonyms
    }
}

extension DisplayRepresentation: @unchecked Sendable {}

extension DisplayRepresentation {
    public struct Image: Equatable, @unchecked Sendable, Codable {
        enum Source: Equatable, Codable {
            case named(String)
            case system(String)
            case data(Data)
            case file(URL, Double?, Double?)
        }

        let source: Source
        let isTemplate: Bool?
        var isCircular = false

        init(source: Source, isTemplate: Bool?, isCircular: Bool = false) {
            self.source = source
            self.isTemplate = isTemplate
            self.isCircular = isCircular
        }

        public init(named name: String, isTemplate: Bool? = nil) {
            self.init(source: .named(name), isTemplate: isTemplate)
        }

        public init(systemName name: String, isTemplate: Bool? = nil) {
            self.init(source: .system(name), isTemplate: isTemplate)
        }

        public init(data: Data, isTemplate: Bool? = nil) {
            self.init(source: .data(data), isTemplate: isTemplate)
        }

        public init(url: URL, isTemplate: Bool? = nil) {
            self.init(source: .file(url, nil, nil), isTemplate: isTemplate)
        }

        public init(url: URL, width: Double, height: Double, isTemplate: Bool? = nil) {
            self.init(source: .file(url, width, height), isTemplate: isTemplate)
        }

        public struct DisplayStyle: Equatable, Sendable {
            let isCircular: Bool

            public static var circular: DisplayStyle { DisplayStyle(isCircular: true) }
            public static var `default`: DisplayStyle { DisplayStyle(isCircular: false) }

            public static func == (a: DisplayStyle, b: DisplayStyle) -> Bool { a.isCircular == b.isCircular }
        }

        public init(named name: String, isTemplate: Bool? = nil, displayStyle: DisplayStyle) {
            self.init(source: .named(name), isTemplate: isTemplate, isCircular: displayStyle.isCircular)
        }

        public init(data: Data, isTemplate: Bool? = nil, displayStyle: DisplayStyle) {
            self.init(source: .data(data), isTemplate: isTemplate, isCircular: displayStyle.isCircular)
        }

        public init(url: URL, isTemplate: Bool? = nil, displayStyle: DisplayStyle) {
            self.init(source: .file(url, nil, nil), isTemplate: isTemplate, isCircular: displayStyle.isCircular)
        }

        public init(url: URL, width: Double, height: Double, isTemplate: Bool? = nil, displayStyle: DisplayStyle) {
            self.init(source: .file(url, width, height), isTemplate: isTemplate, isCircular: displayStyle.isCircular)
        }

        public static func == (a: DisplayRepresentation.Image, b: DisplayRepresentation.Image) -> Bool {
            a.source == b.source && a.isTemplate == b.isTemplate && a.isCircular == b.isCircular
        }
    }
}

public struct IntentDescription: ExpressibleByStringLiteral, @unchecked Sendable {
    public var descriptionText: LocalizedStringResource
    public var categoryName: LocalizedStringResource?
    public var searchKeywords: [LocalizedStringResource]
    public var resultValueName: LocalizedStringResource?

    public init(
        _ descriptionText: LocalizedStringResource, categoryName: LocalizedStringResource? = nil,
        searchKeywords: [LocalizedStringResource] = []
    ) {
        self.init(descriptionText, categoryName: categoryName, searchKeywords: searchKeywords, resultValueName: nil)
    }

    public init(
        _ descriptionText: LocalizedStringResource, categoryName: LocalizedStringResource? = nil,
        searchKeywords: [LocalizedStringResource] = [], resultValueName: LocalizedStringResource?
    ) {
        self.descriptionText = descriptionText
        self.categoryName = categoryName
        self.searchKeywords = searchKeywords
        self.resultValueName = resultValueName
    }

    public init(stringLiteral value: String) {
        self.init(LocalizedStringResource(stringLiteral: value))
    }
}

public struct IntentDialog: ExpressibleByStringInterpolation, @unchecked Sendable {
    public typealias StringInterpolation = String.LocalizationValue.StringInterpolation

    let full: LocalizedStringResource
    let supporting: LocalizedStringResource?
    let systemImageName: String?

    init(full: LocalizedStringResource, supporting: LocalizedStringResource?, systemImage: String?) {
        self.full = full
        self.supporting = supporting
        systemImageName = systemImage
    }

    public init(_ string: LocalizedStringResource) {
        self.init(full: string, supporting: nil, systemImage: nil)
    }

    public init(full: LocalizedStringResource, supporting: LocalizedStringResource) {
        self.init(full: full, supporting: supporting, systemImage: nil)
    }

    public init(full: LocalizedStringResource, systemImageName: String) {
        self.init(full: full, supporting: nil, systemImage: systemImageName)
    }

    public init(full: LocalizedStringResource, supporting: LocalizedStringResource, systemImageName: String) {
        self.init(full: full, supporting: supporting, systemImage: systemImageName)
    }

    public init(stringLiteral value: String) {
        self.init(LocalizedStringResource(stringLiteral: value))
    }

    public init(stringInterpolation: String.LocalizationValue.StringInterpolation) {
        self.init(LocalizedStringResource(String.LocalizationValue(stringInterpolation: stringInterpolation)))
    }
}
