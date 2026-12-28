// The UIKit view of a `Map`, with the program's things on it and the fingers that move it.
//
// Used by `map_screen.swift`, the controls and `MapProxy`.
// Uses `MKMapView` for the map and its sums between places and points.
//
// Main parts, in order: showing a request, the region, placing the elements, shapes, fingers, and
// telling the program.

import CoreLocation
import Foundation
import SwiftUI
import UIKit

@MainActor final class MapHost: UIView, UIGestureRecognizerDelegate {
    let map = MKMapView(frame: .zero)
    private let drawing = UIView()
    private var request = MapRequest()
    private var elements: [MapElement] = []
    private(set) var settings = MapSettings()
    private var placed: [AnyHashable: UIHostingController<AnyView>] = [:]
    private var order: [(key: AnyHashable, element: MapElement)] = []
    /// The position last put on the map, so that only a change of it moves the map again.
    private var applied: MapCameraPosition?
    private var appliedRegion: [Double] = []
    private var lastTrigger: AnyHashable?
    private var animation: Timer?
    private var selectedTag: AnyHashable?

    init() {
        super.init(frame: UIScreen.main.bounds)
        clipsToBounds = true
        map.frame = bounds
        map.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        map.isUserInteractionEnabled = false
        map.backgroundColor = UIColor.secondarySystemBackground
        addSubview(map)
        drawing.frame = bounds
        drawing.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        drawing.isUserInteractionEnabled = false
        addSubview(drawing)
        for recognizer in [
            UIPanGestureRecognizer(target: self, action: #selector(panned)),
            UIPinchGestureRecognizer(target: self, action: #selector(pinched)),
            UITapGestureRecognizer(target: self, action: #selector(tapped)),
        ] {
            recognizer.delegate = self
            addGestureRecognizer(recognizer)
        }
    }

    required init?(coder: NSCoder) { fatalError("A map's view is made in code") }

    func show(_ request: MapRequest, _ elements: [MapElement], _ settings: MapSettings) {
        (self.request, self.elements, self.settings) = (request, elements, settings)
        map.mapType = settings.style.mapType
        map.showsTraffic = settings.style.showsTraffic
        map.pointOfInterestFilter = settings.style.pointsOfInterest.filter
        map.showsUserLocation = request.showsUser
        selectedTag = request.selected?()
        setNeedsLayout()
        layoutIfNeeded()
        follow()
        place()
        animate()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        map.frame = bounds
        drawing.frame = bounds
        place()
    }

    // MARK: The region

    /// Where the player is, only when the program was already allowed to know it.
    var userLocation: CLLocation? {
        let manager = CLLocationManager()
        let status = manager.authorizationStatus
        guard status == .authorizedWhenInUse || status == .authorizedAlways else { return nil }
        return manager.location
    }

    private func follow() {
        let places = elements.flatMap(\.coordinates)
        if let binding = request.region {
            move(ifChanged: binding.wrappedValue)
        } else if let binding = request.rect {
            move(ifChanged: MKCoordinateRegion(binding.wrappedValue))
        } else {
            let wanted = request.position?.wrappedValue ?? request.initial
            // An automatic position follows what is on the map until the player moves it.
            let isNew = applied != wanted || (wanted == .automatic && appliedRegion.isEmpty)
            if isNew, !wanted.movedByUser, let region = wanted.shown(places: places, user: userLocation) {
                applied = wanted
                move(to: region)
            }
        }
        if request.tracking?.wrappedValue != nil && request.tracking?.wrappedValue != .none,
            let user = userLocation {
            var region = map.region
            region.center = user.coordinate
            move(to: region)
        }
    }

    private func move(ifChanged region: MKCoordinateRegion) {
        let values = [
            region.center.latitude, region.center.longitude, region.span.latitudeDelta, region.span.longitudeDelta,
        ]
        guard values != appliedRegion else { return }
        move(to: region)
    }

    /// Puts `region` on the map, kept within the bounds, and tells of the change.
    func move(to region: MKCoordinateRegion, ended: Bool = true) {
        let held = request.bounds?.holding(region) ?? region
        appliedRegion = [
            held.center.latitude, held.center.longitude, held.span.latitudeDelta, held.span.longitudeDelta,
        ]
        map.setRegion(held, animated: false)
        place()
        tell(ended: ended)
    }

    /// A move by the player: the program's bindings get the new place.
    private func moveByPlayer(to region: MKCoordinateRegion, ended: Bool) {
        move(to: region, ended: ended)
        request.region?.wrappedValue = map.region
        request.rect?.wrappedValue = mapRect(of: map.region)
        if let position = request.position {
            var moved = MapCameraPosition.region(map.region)
            moved.movedByUser = true
            applied = moved
            position.wrappedValue = moved
        }
        request.tracking?.wrappedValue = .none
    }

    private func tell(ended: Bool) {
        guard let changed = settings.cameraChanged, ended || settings.cameraFrequency.isContinuous else { return }
        let region = map.region
        let context = MapCameraUpdateContext(
            camera: camera(seeing: region), region: region, rect: mapRect(of: region))
        DispatchQueue.main.async { changed(context) }
    }

    /// Runs the camera through the program's keyframes when its trigger changes.
    private func animate() {
        guard let keyframes = settings.keyframes, keyframes.trigger != lastTrigger else { return }
        let isFirst = lastTrigger == nil
        lastTrigger = keyframes.trigger
        guard !isFirst else { return }
        let (length, value) = keyframes.make(camera(seeing: map.region))
        let start = CACurrentMediaTime()
        animation?.invalidate()
        animation = Timer.scheduledTimer(withTimeInterval: 1.0 / 60, repeats: true) { [weak self] timer in
            MainActor.assumeIsolated {
                let time = min(CACurrentMediaTime() - start, length)
                if let self { self.move(to: region(seenBy: value(time)), ended: time >= length) }
                if time >= length || self == nil { timer.invalidate() }
            }
        }
    }

    // MARK: Placing the elements

    func point(of place: CLLocationCoordinate2D) -> CGPoint {
        return map.convert(place, toPointTo: self)
    }

    func place(atPoint point: CGPoint) -> CLLocationCoordinate2D {
        return map.convert(point, toCoordinateFrom: self)
    }

    private func place() {
        drawing.layer.sublayers?.forEach { $0.removeFromSuperlayer() }
        var shown: Set<AnyHashable> = []
        order = []
        for (index, element) in elements.enumerated() {
            let key = element.identity.isEmpty ? AnyHashable(index) : AnyHashable(element.identity)
            var element = element
            if let tag = element.tag, tag == selectedTag { element.isSelected = true }
            switch element.kind {
            case .view(let spot, let view, let anchor):
                put(view, at: spot, anchor, key, element)
            case .marker(let spot, let label, let hasIcon):
                let balloon = AnyView(MarkerBalloon(label: label, hasIcon: hasIcon, element: element))
                put(balloon, at: spot, .center, key, element)
            case .user(let view, let anchor):
                guard let user = userLocation else { continue }
                let made = view(UserLocation(place: user, facing: nil))
                put(made, at: user.coordinate, anchor, key, element)
            case .line(let places):
                draw(path(places, closed: false), element, fills: false)
                continue
            case .area(let places):
                draw(path(places, closed: true), element, fills: true)
                continue
            case .circle(let center, let radius):
                let middle = point(of: center)
                var north = center
                north.latitude += radius / metersPerDegree
                let size = abs(point(of: north).y - middle.y)
                let box = CGRect(x: middle.x - size, y: middle.y - size, width: size * 2, height: size * 2)
                draw(UIBezierPath(ovalIn: box), element, fills: true)
                continue
            }
            shown.insert(key)
        }
        for (key, controller) in placed where !shown.contains(key) {
            controller.view.removeFromSuperview()
            placed[key] = nil
        }
    }

    private func put(
        _ view: AnyView, at spot: CLLocationCoordinate2D, _ anchor: UnitPoint, _ key: AnyHashable,
        _ element: MapElement
    ) {
        let controller: UIHostingController<AnyView>
        if let known = placed[key] {
            controller = known
            controller.rootView = view
        } else {
            controller = UIHostingController(rootView: view)
            controller.view.backgroundColor = .clear
            controller.view.isUserInteractionEnabled = false
            placed[key] = controller
            addSubview(controller.view)
        }
        let size = controller.sizeThatFits(in: bounds.size)
        let at = point(of: spot)
        controller.view.frame = CGRect(
            x: at.x - size.width * anchor.x, y: at.y - size.height * anchor.y, width: size.width, height: size.height)
        order.append((key, element))
    }

    private func path(_ places: [CLLocationCoordinate2D], closed: Bool) -> UIBezierPath {
        let path = UIBezierPath()
        for (index, spot) in places.enumerated() {
            if index == 0 { path.move(to: point(of: spot)) } else { path.addLine(to: point(of: spot)) }
        }
        if closed { path.close() }
        return path
    }

    private func draw(_ path: UIBezierPath, _ element: MapElement, fills: Bool) {
        let shape = CAShapeLayer()
        shape.path = path.cgPath
        let tint = element.tintColor.map { UIColor($0) } ?? tintColor ?? .systemBlue
        let filled = element.fill.map { UIColor($0) } ?? tint.withAlphaComponent(0.3)
        let hasStrokeOnly = element.strokeColor != nil && element.fill == nil && element.tintColor == nil
        shape.fillColor = fills && !hasStrokeOnly ? filled.cgColor : nil
        let line = element.strokeColor.map { UIColor($0) } ?? (fills ? nil : tint)
        shape.strokeColor = line?.cgColor
        let style = element.strokeStyle
        shape.lineWidth = style?.lineWidth ?? (fills ? 0 : 3)
        shape.lineCap = style.map {
            $0.lineCap == .round ? .round : ($0.lineCap == .square ? .square : .butt)
        } ?? .round
        shape.lineJoin = style.map { $0.lineJoin == .round ? .round : ($0.lineJoin == .bevel ? .bevel : .miter) }
            ?? .round
        if let dash = style?.dash, !dash.isEmpty { shape.lineDashPattern = dash.map { NSNumber(value: Double($0)) } }
        shape.lineDashPhase = style?.dashPhase ?? 0
        drawing.layer.addSublayer(shape)
    }

    // MARK: Fingers

    func gestureRecognizer(
        _ recognizer: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer
    ) -> Bool {
        return other.view === self
    }

    override func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
        if recognizer is UIPanGestureRecognizer { return request.modes.contains(.pan) }
        if recognizer is UIPinchGestureRecognizer { return request.modes.contains(.zoom) }
        return true
    }

    @objc private func panned(_ pan: UIPanGestureRecognizer) {
        let moved = pan.translation(in: self)
        pan.setTranslation(.zero, in: self)
        var region = map.region
        region.center = place(atPoint: CGPoint(x: bounds.midX - moved.x, y: bounds.midY - moved.y))
        moveByPlayer(to: region, ended: pan.state == .ended || pan.state == .cancelled)
    }

    @objc private func pinched(_ pinch: UIPinchGestureRecognizer) {
        zoom(by: pinch.scale, ended: pinch.state == .ended || pinch.state == .cancelled)
        pinch.scale = 1
    }

    /// Shows `factor` times as large.
    func zoom(by factor: CGFloat, ended: Bool = true) {
        guard factor > 0 else { return }
        var region = map.region
        region.span.latitudeDelta = min(max(region.span.latitudeDelta / factor, 0.0005), 160)
        region.span.longitudeDelta = min(max(region.span.longitudeDelta / factor, 0.0005), 340)
        moveByPlayer(to: region, ended: ended)
    }

    func center(on location: CLLocation) {
        var region = map.region
        region.center = location.coordinate
        moveByPlayer(to: region, ended: true)
    }

    @objc private func tapped(_ tap: UITapGestureRecognizer) {
        guard let select = request.select else { return }
        let at = tap.location(in: self)
        let hit = order.reversed().first { entry in
            placed[entry.key]?.view.frame.insetBy(dx: -8, dy: -8).contains(at) ?? false
        }
        selectedTag = hit?.element.tag
        select(selectedTag)
        place()
    }
}
