// Keeps text aligned when a container offers extra room.
//
// Used by the layout modifier and older scrollable content.
// Uses the existing frame and scroll views for placement.
//
// Main parts, in order: alignment settings, layout, and scroll content.

import CoreGraphics

@frozen public enum _VAlignment: Hashable, Sendable { case top, center, bottom }

@frozen nonisolated public struct _AlignmentLayout: ViewModifier, Animatable, Sendable {
    public var horizontal: TextAlignment?
    public var vertical: _VAlignment?

    public init(horizontal: TextAlignment? = nil, vertical: _VAlignment? = nil) {
        (self.horizontal, self.vertical) = (horizontal, vertical)
    }

    public typealias AnimatableData = EmptyAnimatableData
    public typealias Body = Never

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        var inputs = inputs
        if let horizontal = value.horizontal { inputs.environment.multilineTextAlignment = horizontal }
        return body(_Graph(), inputs).changing { item in
            item.changed(size: { offer, item in
                let natural = item.size(offer)
                return CGSize(
                    width: value.horizontal == nil ? natural.width : max(natural.width, offer.width ?? 0),
                    height: value.vertical == nil ? natural.height : max(natural.height, offer.height ?? 0))
            }, place: { place, item in
                let bounds = place.rectangle
                let natural = item.size(place.offer)
                let remainingWidth = max(0, bounds.size.width - natural.width)
                let remainingHeight = max(0, bounds.size.height - natural.height)
                let x: CGFloat
                let y: CGFloat
                let rtl = inputs.environment.layoutDirection == .rightToLeft
                switch value.horizontal {
                case .leading?: x = rtl ? remainingWidth : 0
                case .trailing?: x = rtl ? 0 : remainingWidth
                case .center?: x = remainingWidth / 2
                case nil: x = 0
                }
                switch value.vertical {
                case .center?: y = remainingHeight / 2
                case .bottom?: y = remainingHeight
                case .top?, nil: y = 0
                }
                return Place(CGRect(bounds.left + x, bounds.top + y, natural.width, natural.height), place.offer)
            })
        }
    }
}

public protocol _ScrollableContentProvider {
    associatedtype ScrollableContent: View
    var scrollableContent: ScrollableContent { get }
    associatedtype Root: View
    func root(scrollView: _ScrollView<Self>.Main) -> Root
}

extension _ScrollableContentProvider where Root == _ScrollViewRoot<Self> {
    public func root(scrollView: _ScrollView<Self>.Main) -> _ScrollViewRoot<Self> {
        _ScrollViewRoot(scrollView: scrollView)
    }
}

nonisolated public struct _ScrollViewRoot<Provider: _ScrollableContentProvider>: View {
    let scrollView: _ScrollView<Provider>.Main
    nonisolated public var body: some View { scrollView }
}

nonisolated public struct _ScrollView<Provider: _ScrollableContentProvider>: View {
    public var contentProvider: Provider

    public init(contentProvider: Provider) { self.contentProvider = contentProvider }

    nonisolated public var body: some View { contentProvider.root(scrollView: Main(provider: contentProvider)) }

    nonisolated public struct Main: View {
        let provider: Provider
        public typealias Body = Never

        public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            onMain {
                let content = view.value.provider.scrollableContent
                return make(ScrollView { content }, "scrollable content", inputs)
            }
        }
    }
}

public struct _AligningContentProvider<Content: View>: _ScrollableContentProvider {
    public var content: Content
    public var horizontal: TextAlignment?
    public var vertical: _VAlignment?

    public init(content: Content, horizontal: TextAlignment? = nil, vertical: _VAlignment? = nil) {
        (self.content, self.horizontal, self.vertical) = (content, horizontal, vertical)
    }

    public typealias Root = _ScrollViewRoot<Self>
    public typealias ScrollableContent = ModifiedContent<Content, AligningContentProviderLayout>

    public var scrollableContent: ScrollableContent {
        ModifiedContent(content: content, modifier: AligningContentProviderLayout(
            layout: _AlignmentLayout(horizontal: horizontal, vertical: vertical)))
    }

    public struct AligningContentProviderLayout: ViewModifier, Animatable {
        let layout: _AlignmentLayout
        public typealias Body = Never
        public typealias AnimatableData = EmptyAnimatableData

        nonisolated public static func _makeView(
            modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
        ) -> _ViewOutputs {
            _AlignmentLayout._makeView(modifier: _GraphValue(modifier.value.layout), inputs: inputs, body: body)
        }
    }
}

extension View {
    @MainActor @preconcurrency
    public func _scrollable(
        stretchChildrenToMaxHeight: Bool = false, horizontal: TextAlignment? = .center, vertical: _VAlignment? = .center
    ) -> _ScrollView<_AligningContentProvider<Self>> {
        _ScrollView(contentProvider: _AligningContentProvider(
            content: self, horizontal: horizontal, vertical: vertical))
    }
}
