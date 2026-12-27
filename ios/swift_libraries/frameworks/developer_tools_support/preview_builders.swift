// Collects the contents of preview declarations.
//
// Used by preview macros.
// Uses Swift result builders.
//
// Main parts, in order: repeated preview arguments and single-body builders.

@_weakLinked public struct PreviewArguments<T> {
    private let values: [T]

    init(_ values: [T]) { self.values = values }
}

@available(*, unavailable)
extension PreviewArguments: Sendable {}

@resultBuilder public struct PreviewBodyBuilder<Content> {
    public static func buildBlock(_ content: Content) -> Content { content }

    @available(*, unavailable, message: "A preview requires one expression")
    public static func buildBlock(_ contents: Content...) -> Content { contents[0] }

    @available(*, unavailable, message: "A preview requires one expression")
    public static func buildOptional(_ content: Content?) -> Content { content! }

    @available(*, unavailable, message: "A preview requires one expression")
    public static func buildEither(first: Content) -> Content { first }

    @available(*, unavailable, message: "A preview requires one expression")
    public static func buildEither(second: Content) -> Content { second }

    public static func buildLimitedAvailability(_ content: Content) -> Content { content }
}

@available(*, unavailable)
extension PreviewBodyBuilder: Sendable {}

@resultBuilder public struct PreviewMacroBodyBuilder<Content> {
    public static func buildBlock(_ content: Content) -> Content { content }

    @available(*, unavailable, message: "A preview requires one expression")
    public static func buildBlock(_ contents: Content...) -> Content { contents[0] }

    @available(*, unavailable, message: "A preview requires one expression")
    public static func buildOptional(_ content: Content?) -> Content { content! }

    @available(*, unavailable, message: "A preview requires one expression")
    public static func buildEither(first: Content) -> Content { first }

    @available(*, unavailable, message: "A preview requires one expression")
    public static func buildEither(second: Content) -> Content { second }

    public static func buildLimitedAvailability(_ content: Content) -> Content { content }
}

@available(*, unavailable)
extension PreviewMacroBodyBuilder: Sendable {}

