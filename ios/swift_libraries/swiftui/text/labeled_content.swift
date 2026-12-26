// Shows a value and the title that describes it.
//
// Used by LabeledContent and program-defined styles.
// Uses a stack for the default style and the environment for a custom style.
//
// Main parts, in order: the value view, style configuration, and default layout.

public struct LabeledContent<Label, Content> {
    let label: Label
    let content: Content
}

extension LabeledContent: View where Label: View, Content: View {
    nonisolated public init(@ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label) {
        (self.content, self.label) = (content(), label())
    }

    public var body: some View { StyledLabeledContent(label: label, content: content) }
}

extension LabeledContent where Label == Text, Content: View {
    public init(_ titleKey: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        self.init(content: content) { Text(titleKey) }
    }
    @_disfavoredOverload
    public init<Title: StringProtocol>(_ title: Title, @ViewBuilder content: () -> Content) {
        self.init(content: content) { Text(title) }
    }
}

extension LabeledContent where Label == Text, Content == Text {
    public init<Value: StringProtocol>(_ titleKey: LocalizedStringKey, value: Value) {
        self.init(titleKey) { Text(value).foregroundColor(.secondary) }
    }
    @_disfavoredOverload
    public init<Title: StringProtocol, Value: StringProtocol>(_ title: Title, value: Value) {
        self.init(title) { Text(value).foregroundColor(.secondary) }
    }
}

extension LabeledContent
where Label == LabeledContentStyleConfiguration.Label, Content == LabeledContentStyleConfiguration.Content {
    public init(_ configuration: LabeledContentStyleConfiguration) {
        self.init {
            configuration.content
        } label: {
            configuration.label
        }
    }
}

public struct LabeledContentStyleConfiguration {
    @MainActor @preconcurrency
    public struct Label: View {
        fileprivate let value: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            onMain { make(view.value.value, "label", inputs) }
        }
    }

    @MainActor @preconcurrency
    public struct Content: View {
        fileprivate let value: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            onMain { make(view.value.value, "content", inputs) }
        }
    }

    public let label: Label
    public let content: Content
}

@preconcurrency
@MainActor
public protocol LabeledContentStyle {
    associatedtype Body: View
    typealias Configuration = LabeledContentStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

private struct LabeledContentStyleKey: EnvironmentKey {
    static let defaultValue: ((LabeledContentStyleConfiguration) -> AnyView)? = nil
}

private extension EnvironmentValues {
    var installedLabeledContentStyle: ((LabeledContentStyleConfiguration) -> AnyView)? {
        get { self[LabeledContentStyleKey.self] }
        set { self[LabeledContentStyleKey.self] = newValue }
    }
}

private struct StyledLabeledContent<Label: View, Content: View>: View {
    @Environment(\.installedLabeledContentStyle) private var style
    @Environment(\.dynamicTypeSize) private var size
    let label: Label
    let content: Content

    var body: some View {
        let configuration = LabeledContentStyleConfiguration(
            label: .init(value: AnyView(label)), content: .init(value: AnyView(content)))
        if let style {
            style(configuration).environment(\.installedLabeledContentStyle, nil)
        } else if size.isAccessibilitySize {
            VStack(alignment: .leading) {
                configuration.label
                configuration.content
            }
        } else {
            AutomaticLabeledContentStyle().makeBody(configuration: configuration)
        }
    }
}

nonisolated public struct AutomaticLabeledContentStyle: LabeledContentStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        HStack(alignment: .firstTextBaseline) {
            configuration.label
            Spacer()
            configuration.content
        }
    }
}

extension LabeledContentStyle where Self == AutomaticLabeledContentStyle {
    public static var automatic: Self { Self() }
}

extension View {
    nonisolated public func labeledContentStyle<Style: LabeledContentStyle>(_ style: Style) -> some View {
        environment(
            \.installedLabeledContentStyle,
            { configuration in
                onMain { AnyView(style.makeBody(configuration: configuration)) }
            })
    }
}
