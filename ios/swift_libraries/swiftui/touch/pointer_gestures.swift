// Connects UIKit recognizers and pointer movement to a view's coordinates.
//
// Used by recognizer representables and hover modifiers.
// Uses UIKit recognizers and the spots recorded during layout.
//
// Main parts, in order: coordinate conversion, recognizers, and hover.

import UIKit

@frozen public enum HoverPhase: Equatable {
    case active(CGPoint)
    case ended
}

public struct UIGestureRecognizerRepresentableCoordinateSpaceConverter {
    fileprivate var storage: RecognizerCoordinateStorage

    public var localLocation: CGPoint { return location(in: .local) }
    public var localVelocity: CGPoint? { return velocity(in: .local) }
    public var localTranslation: CGPoint? { return translation(in: .local) }

    public func convert(globalPoint: CGPoint, to coordinateSpace: some CoordinateSpaceProtocol = .local) -> CGPoint {
        return storage.convert(globalPoint, coordinateSpace.coordinateSpace)
    }

    public func location(in coordinateSpace: some CoordinateSpaceProtocol) -> CGPoint {
        return onMain { convert(globalPoint: storage.recognizer?.location(in: nil) ?? .zero, to: coordinateSpace) }
    }

    public func velocity(in coordinateSpace: some CoordinateSpaceProtocol) -> CGPoint? {
        return onMain {
            guard let pan = storage.recognizer as? UIPanGestureRecognizer else { return nil }
            return storage.vector(pan.velocity(in: nil), coordinateSpace.coordinateSpace)
        }
    }

    public func translation(in coordinateSpace: some CoordinateSpaceProtocol) -> CGPoint? {
        return onMain {
            guard let pan = storage.recognizer as? UIPanGestureRecognizer else { return nil }
            return storage.vector(pan.translation(in: nil), coordinateSpace.coordinateSpace)
        }
    }
}

fileprivate final class RecognizerCoordinateStorage {
    weak var recognizer: UIGestureRecognizer?
    let local: Spot
    init(_ spaces: [AnyHashable: Spot]) { local = Spot(spaces) }

    func convert(_ point: CGPoint, _ space: CoordinateSpace) -> CGPoint {
        switch space {
        case .global: return point
        case .local: return local.inside(CGRect(origin: point, size: .zero)).origin
        case let .named(name): return local.spaces[name]?.inside(CGRect(origin: point, size: .zero)).origin ?? point
        }
    }

    func vector(_ vector: CGPoint, _ space: CoordinateSpace) -> CGPoint {
        let origin = convert(.zero, space)
        let end = convert(vector, space)
        return CGPoint(x: end.x - origin.x, y: end.y - origin.y)
    }
}

public struct UIGestureRecognizerRepresentableContext<Representable: UIGestureRecognizerRepresentable> {
    public let coordinator: Representable.Coordinator
    public let converter: UIGestureRecognizerRepresentableCoordinateSpaceConverter
}

@MainActor @preconcurrency
public protocol UIGestureRecognizerRepresentable {
    associatedtype UIGestureRecognizerType: UIGestureRecognizer
    associatedtype Coordinator = Void
    typealias Context = UIGestureRecognizerRepresentableContext<Self>
    typealias CoordinateSpaceConverter = UIGestureRecognizerRepresentableCoordinateSpaceConverter

    func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator
    func makeUIGestureRecognizer(context: Context) -> UIGestureRecognizerType
    func updateUIGestureRecognizer(_ recognizer: UIGestureRecognizerType, context: Context)
    func handleUIGestureRecognizerAction(_ recognizer: UIGestureRecognizerType, context: Context)
}

extension UIGestureRecognizerRepresentable {
    public func updateUIGestureRecognizer(_ recognizer: UIGestureRecognizerType, context: Context) {}
    public func handleUIGestureRecognizerAction(_ recognizer: UIGestureRecognizerType, context: Context) {}
}

extension UIGestureRecognizerRepresentable where Coordinator == Void {
    public func makeCoordinator(converter: CoordinateSpaceConverter) {}
}

private final class RecognizerAction: NSObject {
    var run: () -> Void = {}
    @objc func changed() { run() }
}

private final class RecognizerConnection<Source: UIGestureRecognizerRepresentable> {
    let target = RecognizerAction()
    let storage: RecognizerCoordinateStorage
    let context: Source.Context
    let recognizer: Source.UIGestureRecognizerType

    @MainActor init(_ source: Source, spaces: [AnyHashable: Spot]) {
        storage = RecognizerCoordinateStorage(spaces)
        let converter = Source.CoordinateSpaceConverter(storage: storage)
        context = Source.Context(coordinator: source.makeCoordinator(converter: converter), converter: converter)
        recognizer = source.makeUIGestureRecognizer(context: context)
        storage.recognizer = recognizer
        recognizer.addTarget(target, action: #selector(RecognizerAction.changed))
    }

    @MainActor func update(_ source: Source) {
        target.run = { [weak self] in
            guard let self else { return }
            source.handleUIGestureRecognizerAction(self.recognizer, context: self.context)
        }
        source.updateUIGestureRecognizer(recognizer, context: context)
    }
}

private struct RecognizerModifier<Source: UIGestureRecognizerRepresentable>: ViewModifier {
    let source: Source
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            let source = modifier.value.source
            let connection =
                node.kept["recognizer"] as? RecognizerConnection<Source>
                ?? RecognizerConnection(source, spaces: inputs.around.spaces)
            node.kept["recognizer"] = connection
            connection.update(source)
            return body(_Graph(), inputs).changing { item in
                grouped(item, inputs, "recognizer group") { view in
                    let recognizer = connection.recognizer
                    if recognizer.view !== view { view.addGestureRecognizer(recognizer) }
                    connection.storage.local.note(view.bounds, Look(), view)
                }
            }
        }
    }
}

private struct HoverModifier: ViewModifier {
    let space: CoordinateSpace
    let action: (HoverPhase) -> Void
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            let value = modifier.value
            let target = node.kept["hover target"] as? RecognizerAction ?? RecognizerAction()
            let hover =
                node.kept["hover recognizer"] as? UIHoverGestureRecognizer
                ?? UIHoverGestureRecognizer(target: target, action: #selector(RecognizerAction.changed))
            node.kept["hover target"] = target
            node.kept["hover recognizer"] = hover
            return body(_Graph(), inputs).changing { item in
                grouped(item, inputs, "hover group") { view in
                    if hover.view !== view { view.addGestureRecognizer(hover) }
                    target.run = { [weak view, weak hover] in
                        guard let hover, let view else { return }
                        switch hover.state {
                        case .began, .changed:
                            let point: CGPoint
                            switch value.space {
                            case .local: point = hover.location(in: view)
                            case .global: point = hover.location(in: nil)
                            case let .named(name):
                                let global = hover.location(in: nil)
                                point =
                                    inputs.around.spaces[name]?.inside(CGRect(origin: global, size: .zero)).origin
                                    ?? global
                            }
                            value.action(.active(point))
                        case .ended, .failed, .cancelled: value.action(.ended)
                        default: break
                        }
                    }
                }
            }
        }
    }
}

extension View {
    nonisolated public func gesture<Source: UIGestureRecognizerRepresentable>(_ gesture: Source) -> some View {
        return modifier(RecognizerModifier(source: gesture))
    }

    nonisolated public func onHover(perform action: @escaping (Bool) -> Void) -> some View {
        return modifier(_HoverRegionModifier(action))
    }

    @_disfavoredOverload
    nonisolated public func onContinuousHover(
        coordinateSpace: CoordinateSpace = .local, perform action: @escaping (HoverPhase) -> Void
    ) -> some View {
        return modifier(HoverModifier(space: coordinateSpace, action: action))
    }

    nonisolated public func onContinuousHover(
        coordinateSpace: some CoordinateSpaceProtocol = .local, perform action: @escaping (HoverPhase) -> Void
    ) -> some View {
        return onContinuousHover(coordinateSpace: coordinateSpace.coordinateSpace, perform: action)
    }
}


@frozen nonisolated public struct _HoverRegionModifier: ViewModifier {
    @usableFromInline let callback: (Bool) -> Void
    public typealias Body = Never

    @usableFromInline init(_ callback: @escaping (Bool) -> Void) { self.callback = callback }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let callback = modifier.value.callback
        var previous = false
        let hover = HoverModifier(space: .local, action: { phase in
            let active: Bool
            if case .active = phase { active = true } else { active = false }
            guard active != previous else { return }
            previous = active
            callback(active)
        })
        return HoverModifier._makeView(modifier: _GraphValue(hover), inputs: inputs, body: body)
    }
}
