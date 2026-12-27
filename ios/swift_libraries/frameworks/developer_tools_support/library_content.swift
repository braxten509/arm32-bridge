// Collects items to display in an editor's library.
//
// Used by applications that provide reusable views and modifiers.
// Uses Swift result builders.
//
// Main parts, in order: items, the builder, and providers.

public struct LibraryItem {
    public struct Category {
        private let name: String
        private init(_ name: String) { self.name = name }

        public static let effect = Category("effect")
        public static let layout = Category("layout")
        public static let control = Category("control")
        public static let other = Category("other")
    }

    private let snippet: Any?
    private let visible: Bool
    private let title: String?
    private let category: Category
    private let matchingSignature: String?

    public init<SnippetExpressionType>(
        _ snippet: @autoclosure () -> SnippetExpressionType, visible: Bool = true,
        title: String? = nil, category: Category = .other, matchingSignature: String? = nil
    ) {
        self.snippet = visible ? snippet() : nil
        self.visible = visible
        self.title = title
        self.category = category
        self.matchingSignature = matchingSignature
    }
}

@resultBuilder public struct LibraryContentBuilder {
    public static func buildBlock(_ segments: [LibraryItem]...) -> [LibraryItem] {
        segments.flatMap { $0 }
    }

    public static func buildExpression(_ item: LibraryItem) -> [LibraryItem] { [item] }
    public static func buildExpression(_ items: [LibraryItem]) -> [LibraryItem] { items }
}

public protocol LibraryContentProvider {
    associatedtype ModifierBase = Any
    @LibraryContentBuilder var views: [LibraryItem] { get }
    @LibraryContentBuilder func modifiers(base: ModifierBase) -> [LibraryItem]
}

extension LibraryContentProvider {
    public var views: [LibraryItem] { [] }
    public func modifiers(base: ModifierBase) -> [LibraryItem] { [] }
}

