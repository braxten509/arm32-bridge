// Pairs a title with an icon and lets the surrounding view choose a style.
//
// Used by Label and custom label styles.
// Uses the environment to carry the style and a stack for the usual arrangement.
//
// Main parts, in order: the configuration, Label, and the available styles.

#if canImport(DeveloperToolsSupport)
    import DeveloperToolsSupport
#endif

@preconcurrency
@MainActor
public protocol LabelStyle {
    associatedtype Body: View
    typealias Configuration = LabelStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

public struct LabelStyleConfiguration {
    public struct Title: View {
        fileprivate let appearance: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            make(view.value.appearance, "title", inputs)
        }
    }

    public struct Icon: View {
        fileprivate let appearance: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            make(view.value.appearance, "icon", inputs)
        }
    }

    public let title: Title
    public let icon: Icon
}

private struct LabelStyleKey: EnvironmentKey {
    static let defaultValue: ((LabelStyleConfiguration) -> AnyView)? = nil
}

private extension EnvironmentValues {
    var installedLabelStyle: ((LabelStyleConfiguration) -> AnyView)? {
        get { self[LabelStyleKey.self] }
        set { self[LabelStyleKey.self] = newValue }
    }
}

nonisolated public struct Label<Title: View, Icon: View>: View {
    private let title: Title
    private let icon: Icon

    public init(@ViewBuilder title: () -> Title, @ViewBuilder icon: () -> Icon) {
        (self.title, self.icon) = (title(), icon())
    }

    public var body: some View { StyledLabel(title: title, icon: icon) }
}

private struct StyledLabel<Title: View, Icon: View>: View {
    @Environment(\.installedLabelStyle) private var style
    let title: Title
    let icon: Icon

    var body: some View {
        let configuration = LabelStyleConfiguration(
            title: .init(appearance: AnyView(title)), icon: .init(appearance: AnyView(icon)))
        if let style {
            style(configuration).environment(\.installedLabelStyle, nil)
        } else {
            DefaultLabelStyle().makeBody(configuration: configuration)
        }
    }
}

extension Label where Title == Text, Icon == Image {
    #if canImport(DeveloperToolsSupport)
        nonisolated public init(_ titleKey: LocalizedStringKey, image resource: ImageResource) {
            self.init {
                Text(titleKey)
            } icon: {
                Image(resource)
            }
        }
        @_disfavoredOverload
        nonisolated public init<TitleString: StringProtocol>(_ title: TitleString, image resource: ImageResource) {
            self.init {
                Text(title)
            } icon: {
                Image(resource)
            }
        }
    #endif

    nonisolated public init(_ titleKey: LocalizedStringKey, image name: String) {
        self.init {
            Text(titleKey)
        } icon: {
            Image(decorative: name)
        }
    }
    nonisolated public init(_ titleKey: LocalizedStringKey, systemImage name: String) {
        self.init {
            Text(titleKey)
        } icon: {
            Image(systemName: name)
        }
    }
    @_disfavoredOverload
    nonisolated public init<TitleString: StringProtocol>(_ title: TitleString, image name: String) {
        self.init {
            Text(title)
        } icon: {
            Image(decorative: name)
        }
    }
    @_disfavoredOverload
    nonisolated public init<TitleString: StringProtocol>(_ title: TitleString, systemImage name: String) {
        self.init {
            Text(title)
        } icon: {
            Image(systemName: name)
        }
    }
}

extension Label where Title == LabelStyleConfiguration.Title, Icon == LabelStyleConfiguration.Icon {
    nonisolated public init(_ configuration: LabelStyleConfiguration) {
        self.init {
            configuration.title
        } icon: {
            configuration.icon
        }
    }
}

nonisolated public struct DefaultLabelStyle: LabelStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        TitleAndIconLabelStyle().makeBody(configuration: configuration)
    }
}

nonisolated public struct TitleOnlyLabelStyle: LabelStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View { configuration.title }
}

nonisolated public struct IconOnlyLabelStyle: LabelStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View { configuration.icon }
}

nonisolated public struct TitleAndIconLabelStyle: LabelStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        LabelRow(configuration: configuration)
    }
}

private struct LabelRow: View {
    @Environment(\.labelIconToTitleSpacing) private var spacing
    @Environment(\.labelReservedIconWidth) private var reserved
    let configuration: LabelStyleConfiguration

    var body: some View {
        HStack(spacing: spacing ?? 8) {
            configuration.icon.frame(minWidth: reserved)
            configuration.title
        }
    }
}

extension LabelStyle where Self == DefaultLabelStyle {
    public static var automatic: Self { Self() }
}
extension LabelStyle where Self == TitleOnlyLabelStyle {
    public static var titleOnly: Self { Self() }
}
extension LabelStyle where Self == IconOnlyLabelStyle {
    public static var iconOnly: Self { Self() }
}
extension LabelStyle where Self == TitleAndIconLabelStyle {
    public static var titleAndIcon: Self { Self() }
}

extension View {
    nonisolated public func labelStyle<Style: LabelStyle>(_ style: Style) -> some View {
        environment(
            \.installedLabelStyle,
            { configuration in
                onMain { AnyView(style.makeBody(configuration: configuration)) }
            })
    }
}
