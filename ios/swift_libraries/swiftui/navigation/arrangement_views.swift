// Places a secondary view beside or over a primary view.
//
// Used by arrangement styles and by views that set their size and edge.
// Uses layout offers and the setting values the two views receive.
//
// Main parts, in order: arrangement styles, view settings, and placement.

import CoreGraphics

@preconcurrency @MainActor
public protocol ArrangementViewStyle {
    associatedtype Body: View
    typealias Configuration = ArrangementViewStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

public struct ArrangementViewStyleConfiguration {
    public let primary: Primary
    public let secondary: Secondary

    nonisolated public struct Primary: View {
        public typealias Body = Never
        let view: AnyView

        public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return make(view.value.view, "primary", inputs)
        }
    }

    nonisolated public struct Secondary: View {
        public typealias Body = Never
        let view: AnyView

        public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return make(view.value.view, "secondary", inputs)
        }
    }
}

private struct ArrangementStyleKey: EnvironmentKey {
    static let defaultValue: (@MainActor (ArrangementViewStyleConfiguration) -> AnyView)? = nil
}

nonisolated public struct ArrangementView<Primary: View, Secondary: View>: View {
    let primary: Primary
    let secondary: Secondary
    @Environment(\.[setting: SettingKind<ArrangementStyleKey>()]) private var style

    public init(@ViewBuilder primary: () -> Primary, @ViewBuilder secondary: () -> Secondary) {
        self.primary = primary()
        self.secondary = secondary()
    }

    public init(_ configuration: ArrangementViewStyleConfiguration)
    where Primary == ArrangementViewStyleConfiguration.Primary,
    Secondary == ArrangementViewStyleConfiguration.Secondary {
        primary = configuration.primary
        secondary = configuration.secondary
    }

    public var body: some View {
        let configuration = ArrangementViewStyleConfiguration(primary: .init(view: AnyView(primary)),
                                                              secondary: .init(view: AnyView(secondary)))
        return onMain {
            return style?(configuration) ?? AnyView(
                AutomaticArrangementViewStyle().makeBody(configuration: configuration)
            )
        }
    }
}

nonisolated public struct AutomaticArrangementViewStyle: ArrangementViewStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return ArrangementPlacement(configuration: configuration, axes: .horizontal, overlay: true)
    }
}

nonisolated public struct OverlayArrangementViewStyle: ArrangementViewStyle {
    private var directions: Axis.Set = [.horizontal, .vertical]
    public init() {}

    public func axes(_ axes: Axis.Set) -> Self {
        var changed = self
        changed.directions = axes
        return changed
    }

    public func makeBody(configuration: Configuration) -> some View {
        return ArrangementPlacement(configuration: configuration, axes: directions, overlay: true)
    }
}

nonisolated public struct SplitArrangementViewStyle: ArrangementViewStyle {
    private var directions: Axis.Set = [.horizontal, .vertical]
    public init() {}

    public func axes(_ axes: Axis.Set) -> Self {
        var changed = self
        changed.directions = axes
        return changed
    }

    public func makeBody(configuration: Configuration) -> some View {
        return ArrangementPlacement(configuration: configuration, axes: directions, overlay: false)
    }
}

extension ArrangementViewStyle where Self == AutomaticArrangementViewStyle {
    public static var automatic: Self { return Self() }
}

extension ArrangementViewStyle where Self == OverlayArrangementViewStyle {
    public static var overlay: Self { return Self() }
}

extension ArrangementViewStyle where Self == SplitArrangementViewStyle {
    public static var split: Self { return Self() }
}

private struct ArrangementLimits {
    var minimum: CGFloat?
    var ideal: CGFloat?
    var maximum: CGFloat?

    func constrain(_ value: CGFloat) -> CGFloat {
        return min(max(value, minimum ?? 0), maximum ?? .infinity)
    }
}

private struct ArrangementSettings {
    var horizontalEdge: HorizontalEdge?
    var verticalEdge: VerticalEdge?
    var ratioAcross = ArrangementLimits()
    var ratioDown = ArrangementLimits()
    var width = ArrangementLimits()
    var height = ArrangementLimits()
    var fixed: Axis.Set = []
    var zIndex = 0
}

private enum ArrangementSettingsKey: PreferenceKey {
    static let defaultValue: [(inout ArrangementSettings) -> Void] = []
    static func reduce(value: inout Value, nextValue: () -> Value) { value += nextValue() }
}

private nonisolated struct ArrangementSettingsModifier: ViewModifier {
    typealias Body = Never
    let update: (inout ArrangementSettings) -> Void

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let update = modifier.value.update
        return body(_Graph(), inputs).telling(ArrangementSettingsKey.self) { $0 + [Kept(value: [update])] }
    }
}

private struct ArrangementAxisKey: EnvironmentKey { static let defaultValue: Axis? = nil }
private struct ArrangementOrderKey: EnvironmentKey { static let defaultValue = 0 }

extension EnvironmentValues {
    public var splitArrangementAxis: Axis? {
        get { return self[ArrangementAxisKey.self] }
        set { self[ArrangementAxisKey.self] = newValue }
    }

    public var overlayArrangementZIndex: Int {
        get { return self[ArrangementOrderKey.self] }
        set { self[ArrangementOrderKey.self] = newValue }
    }
}

extension View {
    nonisolated public func arrangementViewStyle(_ style: some ArrangementViewStyle) -> some View {
        return environment(
            \.[setting: SettingKind<ArrangementStyleKey>()], { AnyView(style.makeBody(configuration: $0)) }
        )
    }

    nonisolated public func overlayArrangementEdge(_ edge: HorizontalEdge?) -> some View {
        return modifier(ArrangementSettingsModifier { $0.horizontalEdge = edge })
    }

    nonisolated public func overlayArrangementEdge(_ edge: VerticalEdge?) -> some View {
        return modifier(ArrangementSettingsModifier { $0.verticalEdge = edge })
    }

    nonisolated public func splitArrangementFixedLayoutSize(
        horizontal: Bool = true, vertical: Bool = true
    ) -> some View {
        return modifier(ArrangementSettingsModifier {
            $0.fixed = []
            if horizontal { $0.fixed.insert(.horizontal) }
            if vertical { $0.fixed.insert(.vertical) }
        })
    }

    nonisolated public func splitArrangementLayoutRatio(_ ratio: CGFloat?) -> some View {
        return splitArrangementLayoutRatio(idealHorizontal: ratio, idealVertical: ratio)
    }

    nonisolated public func splitArrangementLayoutRatio(
        minHorizontal: CGFloat? = nil, idealHorizontal: CGFloat? = nil, maxHorizontal: CGFloat? = nil,
        minVertical: CGFloat? = nil, idealVertical: CGFloat? = nil, maxVertical: CGFloat? = nil
    ) -> some View {
        return modifier(ArrangementSettingsModifier {
            $0.ratioAcross = ArrangementLimits(minimum: minHorizontal, ideal: idealHorizontal, maximum: maxHorizontal)
            $0.ratioDown = ArrangementLimits(minimum: minVertical, ideal: idealVertical, maximum: maxVertical)
        })
    }

    nonisolated public func splitArrangementLayoutSize(
        minWidth: CGFloat? = nil, idealWidth: CGFloat? = nil, maxWidth: CGFloat? = nil,
        minHeight: CGFloat? = nil, idealHeight: CGFloat? = nil, maxHeight: CGFloat? = nil
    ) -> some View {
        return modifier(ArrangementSettingsModifier {
            $0.width = ArrangementLimits(minimum: minWidth, ideal: idealWidth, maximum: maxWidth)
            $0.height = ArrangementLimits(minimum: minHeight, ideal: idealHeight, maximum: maxHeight)
        })
    }
}

private nonisolated struct ArrangementPlacement: View {
    typealias Body = Never
    let configuration: ArrangementViewStyleConfiguration
    let axes: Axis.Set
    let overlay: Bool

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        let axis: Axis = value.axes.contains(.horizontal) ? .horizontal : .vertical
        var primary = inputs
        var secondary = inputs
        primary.environment.splitArrangementAxis = value.overlay ? nil : axis
        secondary.environment.splitArrangementAxis = value.overlay ? nil : axis
        secondary.environment.overlayArrangementZIndex = value.overlay ? 1 : 0
        let front = make(value.configuration.secondary, "secondary", secondary)
        let back = make(value.configuration.primary, "primary", primary)
        return _ViewOutputs(items: {
            var settings = ArrangementSettings()
            front.preference(ArrangementSettingsKey.self).forEach { $0(&settings) }
            return [value.placement(back: layered(back.items(), .center), front: layered(front.items(), .center),
                                    axis: axis, settings: settings)]
        }, preferences: { back.preferences($0) + front.preferences($0) })
    }

    private func placement(back: Item, front: Item, axis: Axis, settings: ArrangementSettings) -> Item {
        func sizes(_ offer: ProposedViewSize) -> (CGSize, CGSize) {
            let width = offer.width
            let height = offer.height
            let ideal = front.size(.unspecified)
            let idealWidth = settings.width.ideal ?? ideal.width
            let idealHeight = settings.height.ideal ?? ideal.height
            let across = width.map { $0 * settings.ratioAcross.constrain(settings.ratioAcross.ideal ?? 0.5) }
            let down = height.map { $0 * settings.ratioDown.constrain(settings.ratioDown.ideal ?? 0.5) }
            let frontWidth = settings.width.constrain(!overlay && axis == .horizontal &&
                !settings.fixed.contains(.horizontal) ? across ?? idealWidth : idealWidth)
            let frontHeight = settings.height.constrain(!overlay && axis == .vertical &&
                !settings.fixed.contains(.vertical) ? down ?? idealHeight : idealHeight)
            let lateral = !overlay && axis == .horizontal
            let vertical = !overlay && axis == .vertical
            let fore = CGSize(width: min(width ?? .infinity, lateral || overlay ? frontWidth : width ?? frontWidth),
                              height: min(
                                  height ?? .infinity, vertical || overlay ? frontHeight : height ?? frontHeight
                              )
                          )
            let rear = back.size(ProposedViewSize(width: width.map { max(0, $0 - (lateral ? fore.width : 0)) },
                                                  height: height.map { max(0, $0 - (vertical ? fore.height : 0)) }))
            return (rear, fore)
        }
        return Item(size: { offer in
            let (rear, fore) = sizes(offer)
            return CGSize(width: !overlay && axis == .horizontal ? rear.width + fore.width : max(
                rear.width, fore.width
            ),
                          height: !overlay && axis == .vertical ? rear.height + fore.height : max(
                              rear.height, fore.height
                          )
                      )
        }, place: { place, look, host in
            let rectangle = place.rectangle
            let (_, fore) = sizes(ProposedViewSize(rectangle.size))
            let leading = settings.horizontalEdge == .leading
            let top = settings.verticalEdge == .top
            let sideways = !overlay && axis == .horizontal
            let down = !overlay && axis == .vertical
            let rear = CGRect(rectangle.left + (sideways && leading ? fore.width : 0),
                              rectangle.top + (down && top ? fore.height : 0),
                              max(0, rectangle.size.width - (sideways ? fore.width : 0)),
                              max(0, rectangle.size.height - (down ? fore.height : 0)))
            let left = leading ? rectangle.left : rectangle.right - fore.width
            let above = top ? rectangle.top : rectangle.bottom - fore.height
            let frontRoom = CGRect(left, above, fore.width, fore.height)
            back.place(aligned(back, ProposedViewSize(rear.size), in: rear, .center), look, host)
            front.place(aligned(front, ProposedViewSize(frontRoom.size), in: frontRoom, .center), look, host)
        })
    }
}
