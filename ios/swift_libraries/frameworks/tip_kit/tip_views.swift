// The tip shown inline: the view, its styles and what an app may change about its look.
//
// Used by apps' screens, the popover modifier and the UIKit tip views.
// Uses the tip datastore and SwiftUI.
//
// Main parts, in order: style and configuration, the default style, the view, the arrow, then modifiers.

import Foundation
import SwiftUI

@MainActor public protocol TipViewStyle {
    typealias Configuration = TipViewStyleConfiguration
    associatedtype Body: View
    @ViewBuilder @MainActor func makeBody(configuration: Self.Configuration) -> Self.Body
}

public struct TipViewStyleConfiguration {
    public let tip: any Tip
    let callback: @MainActor @Sendable (Tips.Action) -> Void

    @MainActor public var image: Image? {
        tip.image
    }

    @MainActor public var title: Text? {
        tip.title
    }

    @MainActor public var message: Text? {
        tip.message
    }

    @MainActor public var actions: [Tips.Action] {
        tip.actions
    }
}

extension TipViewStyleConfiguration: Sendable {}

@MainActor public struct MiniTipViewStyle: TipViewStyle {
    nonisolated init() {}

    @MainActor public func makeBody(configuration: MiniTipViewStyle.Configuration) -> some View {
        MiniTipBody(configuration: configuration)
    }
}

extension TipViewStyle where Self == MiniTipViewStyle {
    nonisolated public static var miniTip: MiniTipViewStyle {
        MiniTipViewStyle()
    }
}

@available(*, unavailable)
extension MiniTipViewStyle: Sendable {}

// Sizes of the small style, from an iPhone's 300 point wide tip being 83 high with one line each.
private let tipPadding: CGFloat = 16
private let tipHeightPadding: CGFloat = 19
private let tipImage: CGFloat = 38
private let tipCorner: CGFloat = 13
private let arrowSize = CGSize(width: 26, height: 13)

private struct MiniTipBody: View {
    let configuration: TipViewStyleConfiguration
    @Environment(\.tipLook) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: 12) {
                if let image = configuration.image {
                    picture(image)
                }
                VStack(alignment: .leading, spacing: 3) {
                    if let title = configuration.title {
                        title.font(.headline)
                    }
                    if let message = configuration.message {
                        message.font(.subheadline).foregroundStyle(.secondary)
                    }
                }
                Spacer(minLength: 0)
                Button {
                    configuration.tip.invalidate(reason: .tipClosed)
                } label: {
                    Image(systemName: "xmark").font(.subheadline.weight(.semibold)).foregroundStyle(.tertiary)
                }
                .buttonStyle(.plain)
            }
            ForEach(configuration.actions) { action in
                Divider().padding(.vertical, 10)
                Button {
                    action.handler()
                    configuration.callback(action)
                } label: {
                    action.label().font(.subheadline)
                }
                .buttonStyle(.borderless)
            }
        }
        .padding(.horizontal, tipPadding)
        .padding(.vertical, tipHeightPadding)
    }

    @ViewBuilder private func picture(_ image: Image) -> some View {
        let size = look.imageSize ?? CGSize(width: tipImage, height: tipImage)
        let sized = image.resizable().scaledToFit().frame(width: size.width, height: size.height)
        switch look.imageStyles.count {
        case 0: sized.foregroundStyle(Color.accentColor)
        case 1: sized.foregroundStyle(look.imageStyles[0])
        case 2: sized.foregroundStyle(look.imageStyles[0], look.imageStyles[1])
        default: sized.foregroundStyle(look.imageStyles[0], look.imageStyles[1], look.imageStyles[2])
        }
    }
}

/// What the modifiers above a tip say about its look.
struct TipLook {
    var background: AnyShapeStyle?
    var cornerRadius: CGFloat?
    var antialiased = true
    var imageSize: CGSize?
    var imageStyles: [AnyShapeStyle] = []
    var style: (any TipViewStyle)?
    var interaction: PresentationBackgroundInteraction?
}

private struct TipLookKey: EnvironmentKey {
    static var defaultValue: TipLook {
        TipLook()
    }
}

extension EnvironmentValues {
    var tipLook: TipLook {
        get { self[TipLookKey.self] }
        set { self[TipLookKey.self] = newValue }
    }
}

@MainActor private func styled<Style: TipViewStyle>(
    _ style: Style, _ configuration: TipViewStyleConfiguration
) -> AnyView {
    AnyView(style.makeBody(configuration: configuration))
}

/// Where each anchored view lies on the screen, for tips pointing at them.
@MainActor final class TipAnchors: ObservableObject {
    static let shared = TipAnchors()
    @Published var places: [AnyHashable: CGRect] = [:]
}

private struct Triangle: Shape {
    let edge: Edge

    nonisolated func path(in rect: CGRect) -> Path {
        var path = Path()
        switch edge {
        case .top:
            path.move(to: CGPoint(x: rect.minX, y: rect.maxY))
            path.addLine(to: CGPoint(x: rect.midX, y: rect.minY))
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
        case .bottom:
            path.move(to: CGPoint(x: rect.minX, y: rect.minY))
            path.addLine(to: CGPoint(x: rect.midX, y: rect.maxY))
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.minY))
        case .leading:
            path.move(to: CGPoint(x: rect.maxX, y: rect.minY))
            path.addLine(to: CGPoint(x: rect.minX, y: rect.midY))
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
        case .trailing:
            path.move(to: CGPoint(x: rect.minX, y: rect.minY))
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.midY))
            path.addLine(to: CGPoint(x: rect.minX, y: rect.maxY))
        }
        path.closeSubpath()
        return path
    }
}

/// The styled content of one tip, with its background and arrow.
struct TipCard: View {
    let tip: any Tip
    let arrowEdge: Edge?
    let anchorID: AnyHashable?
    let inPopover: Bool
    let action: @MainActor @Sendable (Tips.Action) -> Void
    @Environment(\.tipLook) private var look
    @ObservedObject private var anchors = TipAnchors.shared

    var body: some View {
        let configuration = TipViewStyleConfiguration(tip: tip, callback: action)
        let content = look.style.map { styled($0, configuration) } ?? styled(MiniTipViewStyle(), configuration)
        if inPopover {
            content
        } else {
            let background = look.background ?? AnyShapeStyle(Color(uiColor: .secondarySystemBackground))
            let card = content
                .background(background)
                .clipShape(RoundedRectangle(cornerRadius: look.cornerRadius ?? tipCorner, style: .continuous))
            switch arrowEdge {
            case nil:
                card
            case .top?:
                VStack(spacing: 0) {
                    arrow(.top, background)
                    card
                }
            case .bottom?:
                VStack(spacing: 0) {
                    card
                    arrow(.bottom, background)
                }
            case .leading?:
                HStack(spacing: 0) {
                    arrow(.leading, background)
                    card
                }
            case .trailing?:
                HStack(spacing: 0) {
                    card
                    arrow(.trailing, background)
                }
            }
        }
    }

    @ViewBuilder private func arrow(_ edge: Edge, _ background: AnyShapeStyle) -> some View {
        let flat = edge == .top || edge == .bottom
        let shape = Triangle(edge: edge).fill(background)
            .frame(width: flat ? arrowSize.width : arrowSize.height, height: flat ? arrowSize.height : arrowSize.width)
        if flat, let anchorID, let anchor = anchors.places[anchorID] {
            GeometryReader { geometry in
                let frame = geometry.frame(in: .global)
                let x = min(max(anchor.midX - frame.minX, arrowSize.width), frame.width - arrowSize.width)
                shape.position(x: x, y: arrowSize.height / 2)
            }
            .frame(height: arrowSize.height)
        } else {
            shape
        }
    }
}

@MainActor public struct TipView<Content>: View where Content: Tip {
    private let tip: (any Tip)?
    private let isPresented: Binding<Bool>?
    private let arrowEdge: Edge?
    private let anchorID: AnyHashable?
    private let action: @MainActor @Sendable (Tips.Action) -> Void
    @ObservedObject private var store = TipStore.shared

    private init(
        any tip: (any Tip)?, isPresented: Binding<Bool>?, arrowEdge: Edge?, anchorID: AnyHashable?,
        action: @escaping @MainActor @Sendable (Tips.Action) -> Void
    ) {
        self.tip = tip
        self.isPresented = isPresented
        self.arrowEdge = arrowEdge
        self.anchorID = anchorID
        self.action = action
    }

    @MainActor public var body: some View {
        if let tip, tip.status == .available, isPresented?.wrappedValue != false {
            TipCard(
                tip: tip, arrowEdge: arrowEdge, anchorID: anchorID, inPopover: false, action: action
            )
            .onAppear {
                TipStore.shared.appeared(tip.id)
                isPresented?.wrappedValue = true
            }
            .onDisappear {
                TipStore.shared.disappeared(tip.id)
            }
        }
    }
}

extension TipView: Sendable {}

extension TipView {
    @preconcurrency
    @MainActor public init(
        _ tip: (any Tip)?, isPresented: Binding<Bool>? = nil, arrowEdge: Edge? = nil,
        action: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) where Content == AnyTip {
        self.init(any: tip, isPresented: isPresented, arrowEdge: arrowEdge, anchorID: nil, action: action)
    }

    @preconcurrency
    @MainActor public init<AnchorID>(
        _ tip: (any Tip)?, isPresented: Binding<Bool>? = nil, arrowEdge: Edge? = nil, anchorID: AnchorID,
        action: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) where Content == AnyTip, AnchorID: Hashable, AnchorID: Sendable {
        self.init(
            any: tip, isPresented: isPresented, arrowEdge: arrowEdge, anchorID: AnyHashable(anchorID), action: action)
    }

    @_disfavoredOverload
    @preconcurrency
    @MainActor public init(
        _ tip: (any Tip)?, arrowEdge: Edge? = nil,
        action: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) where Content == AnyTip {
        self.init(any: tip, isPresented: nil, arrowEdge: arrowEdge, anchorID: nil, action: action)
    }

    @_disfavoredOverload
    @preconcurrency
    @MainActor public init(
        _ tip: Content, arrowEdge: Edge? = nil,
        action: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) {
        self.init(any: tip, isPresented: nil, arrowEdge: arrowEdge, anchorID: nil, action: action)
    }
}

extension View {
    nonisolated private func tipLook(_ change: @escaping (inout TipLook) -> Void) -> some View {
        transformEnvironment(\.tipLook) { change(&$0) }
    }

    nonisolated public func tipBackground<S>(_ style: S) -> some View where S: ShapeStyle {
        tipLook { $0.background = AnyShapeStyle(style) }
    }

    nonisolated public func tipCornerRadius(_ cornerRadius: CGFloat, antialiased: Bool = true) -> some View {
        tipLook {
            $0.cornerRadius = cornerRadius
            $0.antialiased = antialiased
        }
    }

    nonisolated public func tipAnchor<AnchorID>(_ id: AnchorID) -> some View
    where AnchorID: Hashable, AnchorID: Sendable {
        let key = UnsafeHolder(AnyHashable(id))
        return background(
            GeometryReader { geometry in
                let frame = geometry.frame(in: .global)
                Color.clear
                    .onAppear { MainActor.assumeIsolated { TipAnchors.shared.places[key.value] = frame } }
                    .onChange(of: frame) { _, moved in
                        MainActor.assumeIsolated { TipAnchors.shared.places[key.value] = moved }
                    }
            })
    }

    nonisolated public func tipBackgroundInteraction(
        _ interaction: PresentationBackgroundInteraction
    ) -> some View {
        tipLook { $0.interaction = interaction }
    }

    nonisolated public func tipImageSize(_ size: CGSize) -> some View {
        tipLook { $0.imageSize = size }
    }

    nonisolated public func tipImageStyle<S>(_ style: S) -> some View where S: ShapeStyle {
        tipLook { $0.imageStyles = [AnyShapeStyle(style)] }
    }

    nonisolated public func tipImageStyle<S1, S2>(_ primary: S1, _ secondary: S2) -> some View
    where S1: ShapeStyle, S2: ShapeStyle {
        tipLook { $0.imageStyles = [AnyShapeStyle(primary), AnyShapeStyle(secondary)] }
    }

    nonisolated public func tipImageStyle<S1, S2, S3>(_ primary: S1, _ secondary: S2, _ tertiary: S3) -> some View
    where S1: ShapeStyle, S2: ShapeStyle, S3: ShapeStyle {
        tipLook { $0.imageStyles = [AnyShapeStyle(primary), AnyShapeStyle(secondary), AnyShapeStyle(tertiary)] }
    }

    nonisolated public func tipViewStyle(_ style: some TipViewStyle) -> some View {
        let held = UnsafeHolder(style)
        return tipLook { $0.style = held.value }
    }
}
