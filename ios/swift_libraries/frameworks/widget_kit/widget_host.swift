// The entry of a widget extension, and Game Bridge's own calls to list its widgets and draw one into a picture.
//
// Used by widget extensions (`main`), and by the side that shows widgets on the home screen.
// Uses the records of `configurations.swift` and SwiftUI's `ImageRenderer`.
//
// Main parts, in order: the registry, `main`, the list, the picture of a timeline widget, and of a live activity.
//
// The C calls (all answer on the main thread; texts are UTF-8, valid only during the answer):
// - `gamebridge_widget_list(context, done(context, json))`: `[{"kind", "name", "description", "role", "families"}]`,
//   role "timeline", "activity" or "control", families as Apple's numbers.
// - `gamebridge_widget_picture(kind, family, width, height, scale, time, context, done)`: asks the provider and draws
//   the entry shown at `time` (seconds since 1970) in a widget of `width` by `height` points. `done(context, png,
//   count, next, link)`: the picture (count 0 when there is none), when to ask again (seconds since 1970, -1 never),
//   and the address a touch opens, or null. Corners are square: the home screen rounds them.
//   `done` comes once, also when the provider doesn't answer; `next` is never sooner than five minutes from now.
// - `gamebridge_activity_picture(type, id, attributes, content, stale, width, scale, context, done)`: the lock screen
//   view of a live activity, from the JSON that ActivityKit's listener gives.

import ActivityKit
import Foundation
import SwiftUI
import UIKit

/// The widgets this program's `main` declared.
final class WidgetRegistry: @unchecked Sendable {
    static let shared = WidgetRegistry()

    private let lock = NSLock()
    private var declared: [WidgetRecord] = []

    var records: [WidgetRecord] {
        lock.lock()
        defer { lock.unlock() }
        return declared
    }

    func add(_ configurations: [Any]) {
        lock.lock()
        declared += configurations.compactMap { $0 as? WidgetRecord }
        lock.unlock()
    }
}

/// Keeps the extension running, as the system's does, so that pictures can be asked for.
@MainActor private func serve() {
    let never = Timer(fire: .distantFuture, interval: 0, repeats: false) { _ in }
    RunLoop.main.add(never, forMode: .default)
    RunLoop.main.run()
}

@MainActor private func configurations<Element: Widget>(of widget: Element) -> [Any] {
    _gamebridgeMakeWidget(widget.body)._gamebridgeConfigurations
}

extension Widget {
    @MainActor public static func main() {
        WidgetRegistry.shared.add(configurations(of: Self()))
        serve()
    }
}

extension WidgetBundle {
    @MainActor public static func main() {
        WidgetRegistry.shared.add(configurations(of: Self().body))
        serve()
    }
}

extension ControlWidget {
    @MainActor public static func main() {
        WidgetRegistry.shared.add(configurations(of: _ControlWidgetAdaptor(Self())))
        serve()
    }
}

/// What the list says about one widget.
private struct ListedWidget: Codable {
    var kind: String
    var name: String
    var description: String
    var role: String
    var families: [Int]
}

public typealias _GamebridgeWidgetList = @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>) -> Void
public typealias _GamebridgeWidgetPicture = @convention(c) (
    UnsafeMutableRawPointer?, UnsafePointer<UInt8>?, Int, Double, UnsafePointer<CChar>?
) -> Void

@_cdecl("gamebridge_widget_list")
public func gamebridgeWidgetList(_ context: UnsafeMutableRawPointer?, _ done: @escaping _GamebridgeWidgetList) {
    let caller = Unchecked(context)
    DispatchQueue.main.async {
        onMain {
            let environment = EnvironmentValues()
            let listed = WidgetRegistry.shared.records.map { record in
                let role =
                    switch record.role {
                    case .timeline: "timeline"
                    case .activity: "activity"
                    case .control: "control"
                    }
                return ListedWidget(
                    kind: record.kind, name: record.name?._resolveText(in: environment) ?? "",
                    description: record.about?._resolveText(in: environment) ?? "", role: role,
                    families: record.families.map(\.rawValue))
            }
            let data = (try? JSONEncoder().encode(listed)) ?? Data("[]".utf8)
            String(decoding: data, as: UTF8.self).withCString { done(caller.value, $0) }
        }
    }
}

/// The margin an iPhone leaves around a widget's content.
private let contentMargin: CGFloat = 16

private func displaySize(_ width: Double, _ height: Double) -> CGSize { CGSize(width: width, height: height) }

/// The least time before a provider is asked again, the five minutes Apple asks for between entries.
private let leastReload: TimeInterval = 5 * 60
/// How long a provider may take to answer.
private let answerTime: TimeInterval = 30

/// Lets the caller be answered once, by the provider or by the deadline. Used on the main thread alone.
private final class FirstAnswer: @unchecked Sendable {
    private var given = false

    func take() -> Bool {
        defer { given = true }
        return !given
    }
}

/// When the picture is to be made anew: at the next entry after `time`, or when the provider wants to be asked
/// again, whichever is first; in seconds since 1970, -1 never.
private func nextAsk(_ answer: WidgetAnswer, after time: Date) -> Double {
    let entry = answer.moments.map(\.date).filter { $0 > time }.min()
    let never = answer.policy.date == .distantFuture
    let reload = never ? nil : (answer.policy.date ?? answer.moments.last?.date ?? .distantPast)
    guard let wanted = [entry, reload].compactMap({ $0 }).min() else { return -1 }
    // An end that has passed would have the provider asked again at once, for ever.
    return max(wanted, Date().addingTimeInterval(leastReload)).timeIntervalSince1970
}

@_cdecl("gamebridge_widget_picture")
public func gamebridgeWidgetPicture(
    _ kind: UnsafePointer<CChar>, _ family: Int32, _ width: Double, _ height: Double, _ scale: Double,
    _ time: Double, _ context: UnsafeMutableRawPointer?, _ done: @escaping _GamebridgeWidgetPicture
) {
    let name = String(cString: kind)
    let caller = Unchecked(context)
    DispatchQueue.main.async {
        onMain {
            let record = WidgetRegistry.shared.records.first { $0.kind == name && $0.role == .timeline }
            guard let record, let ask = record.ask, let size = WidgetFamily(rawValue: Int(family)) else {
                done(caller.value, nil, 0, -1, nil)
                return
            }
            let shown = TimelineProviderContext(family: size, isPreview: false, displaySize: displaySize(width, height))
            let marginsDisabled = record.marginsDisabled
            let first = FirstAnswer()
            DispatchQueue.main.asyncAfter(deadline: .now() + answerTime) {
                guard first.take() else { return }
                done(caller.value, nil, 0, Date().addingTimeInterval(leastReload).timeIntervalSince1970, nil)
            }
            ask(shown) { answer in
                let carried = Unchecked(answer)
                DispatchQueue.main.async {
                    guard first.take() else { return }
                    onMain {
                        draw(
                            carried.value, family: size, size: displaySize(width, height), scale: scale,
                            time: Date(timeIntervalSince1970: time), marginsDisabled: marginsDisabled,
                            context: caller.value, done: done)
                    }
                }
            }
        }
    }
}

@MainActor private func draw(
    _ answer: WidgetAnswer, family: WidgetFamily, size: CGSize, scale: Double, time: Date, marginsDisabled: Bool,
    context: UnsafeMutableRawPointer?, done: @escaping _GamebridgeWidgetPicture
) {
    let next = nextAsk(answer, after: time)
    guard let moment = answer.moments.last(where: { $0.date <= time }) ?? answer.moments.first else {
        done(context, nil, 0, next, nil)
        return
    }
    let margin = marginsDisabled ? 0 : contentMargin
    let margins = EdgeInsets(top: margin, leading: margin, bottom: margin, trailing: margin)
    let link = WidgetLink()
    let view = moment.view()
        .padding(margins)
        .frame(width: size.width, height: size.height)
        ._gamebridgeWidgetBackground(removed: false)
        .onPreferenceChange(WidgetLinkKey.self) { link.address = $0 }
        .environment(\._gamebridgeWidgetFamily, family)
        .environment(\._gamebridgeWidgetMargins, margins)
    let renderer = ImageRenderer(content: view)
    renderer.scale = scale
    let picture = renderer.uiImage?.pngData() ?? Data()
    let caller = Unchecked(context)
    // What the views say about themselves is heard one turn after they were laid out.
    DispatchQueue.main.async {
        deliver(picture, next: next, link: link.address, context: caller.value, done: done)
    }
}

private final class WidgetLink: @unchecked Sendable {
    var address: URL?
}

private func deliver(
    _ picture: Data, next: Double, link: URL?, context: UnsafeMutableRawPointer?, done: _GamebridgeWidgetPicture
) {
    picture.withUnsafeBytes { bytes in
        let start = bytes.bindMemory(to: UInt8.self).baseAddress
        if let link {
            link.absoluteString.withCString { done(context, start, bytes.count, next, $0) }
        } else {
            done(context, start, bytes.count, next, nil)
        }
    }
}

@_cdecl("gamebridge_activity_picture")
public func gamebridgeActivityPicture(
    _ type: UnsafePointer<CChar>, _ id: UnsafePointer<CChar>, _ attributes: UnsafePointer<CChar>,
    _ content: UnsafePointer<CChar>, _ isStale: Bool, _ width: Double, _ scale: Double,
    _ context: UnsafeMutableRawPointer?, _ done: @escaping _GamebridgeWidgetPicture
) {
    let name = String(cString: type)
    let identifier = String(cString: id)
    let fixed = Data(String(cString: attributes).utf8)
    let state = Data(String(cString: content).utf8)
    let caller = Unchecked(context)
    DispatchQueue.main.async {
        onMain {
            let record = WidgetRegistry.shared.records.first { $0.role == .activity && $0.activityName == name }
            guard let view = record?.activity?(identifier, fixed, state, isStale) else {
                done(caller.value, nil, 0, -1, nil)
                return
            }
            let renderer = ImageRenderer(content: view.frame(width: width)._gamebridgeWidgetBackground(removed: false))
            renderer.scale = scale
            renderer.proposedSize = ProposedViewSize(width: width, height: nil)
            deliver(renderer.uiImage?.pngData() ?? Data(), next: -1, link: nil, context: caller.value, done: done)
        }
    }
}
