// Stores previews and the settings that describe them.
//
// Used by SwiftUI preview declarations.
// Uses Core Graphics for fixed preview sizes.
//
// Main parts, in order: preview records, settings, and common layout traits.

import CoreGraphics

@MainActor public struct Preview: Sendable {
    public enum ViewTraits {}

    public let name: String?
    public let traits: [PreviewTrait<ViewTraits>]
    private let pages: [@MainActor () -> Any]

    public init(
        name: String?, traits: [PreviewTrait<ViewTraits>], pages: [@MainActor () -> Any]
    ) {
        self.name = name
        self.traits = traits
        self.pages = pages
    }

    public var count: Int { return pages.count }
    public func makePage(at position: Int) -> Any { return pages[position]() }
}

@MainActor public struct PreviewTrait<T>: Sendable {
    private let values: [Any]

    public init(_ traits: PreviewTrait<T>...) { values = traits.flatMap { $0.values } }

    public init(value: Any) { values = [value] }

    public func values<Value>(of type: Value.Type) -> [Value] { return values.compactMap { $0 as? Value } }
}

@available(iOS 13.0, *)
@_originallyDefinedIn(module: "SwiftUI", iOS 17.0)
public enum PreviewLayout: Sendable {
    case device
    case sizeThatFits
    case fixed(width: CGFloat, height: CGFloat)
}

private enum PreviewAccess { case assistive }

private enum PreviewOrientation { case portrait, portraitUpsideDown, landscapeLeft, landscapeRight }

extension PreviewTrait where T == Preview.ViewTraits {
    public static var defaultLayout: Self { return Self(value: PreviewLayout.device) }
    public static var sizeThatFitsLayout: Self { return Self(value: PreviewLayout.sizeThatFits) }

    public static func fixedLayout(width: CGFloat, height: CGFloat) -> Self {
        return Self(value: PreviewLayout.fixed(width: width, height: height))
    }

    public static var assistiveAccess: Self { Self(value: PreviewAccess.assistive) }

    public static var portrait: Self { return Self(value: PreviewOrientation.portrait) }
    public static var portraitUpsideDown: Self { return Self(value: PreviewOrientation.portraitUpsideDown) }
    public static var landscapeLeft: Self { return Self(value: PreviewOrientation.landscapeLeft) }
    public static var landscapeRight: Self { return Self(value: PreviewOrientation.landscapeRight) }
}

public protocol PreviewRegistry {
    static var fileID: String { get }
    static var line: Int { get }
    static var column: Int { get }
    @MainActor static func makePreview() throws -> Preview
    static var preview: Preview { get }
}

extension PreviewRegistry {
    public static var preview: Preview {
        return MainActor.assumeIsolated {
            return (try? makePreview()) ?? Preview(name: nil, traits: [], pages: [])
        }
    }
}

public struct PreviewUnavailable: Error {
    public init() {}
}
