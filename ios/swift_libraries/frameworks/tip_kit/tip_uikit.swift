// Tips for apps built with UIKit: a view and a popover controller.
//
// Used by UIKit apps.
// Uses the shared tip host.
//
// Main parts, in order: the tip view, then the popover controller and its delegate.

import Foundation
import SwiftUI
import UIKit

@objc @MainActor final public class TipUIView: UIView {
    private let host = TipHost()
    private var color: UIColor?

    final public var backgroundStyle: any ShapeStyle {
        get { host.look.background ?? AnyShapeStyle(Color(uiColor: .secondarySystemBackground)) }
        set { change { $0.background = AnyShapeStyle(newValue) } }
    }

    final public var cornerRadius: CGFloat {
        get { host.look.cornerRadius ?? 13 }
        set { change { $0.cornerRadius = newValue } }
    }

    final public var imageSize: CGSize {
        get { host.look.imageSize ?? CGSize(width: 38, height: 38) }
        set { change { $0.imageSize = newValue } }
    }

    final public var imageStyle: (any ShapeStyle)? {
        get { host.look.imageStyles.first }
        set { change { $0.imageStyles = newValue.map { [AnyShapeStyle($0)] } ?? [] } }
    }

    final public var viewStyle: any TipViewStyle {
        get { host.look.style ?? MiniTipViewStyle.miniTip }
        set { change { $0.style = newValue } }
    }

    override final public var backgroundColor: UIColor? {
        get { color }
        set {
            color = newValue
            change { $0.background = newValue.map { AnyShapeStyle(Color(uiColor: $0)) } }
        }
    }

    override final public var intrinsicContentSize: CGSize {
        let size = host.size(fitting: bounds.width)
        return CGSize(width: UIView.noIntrinsicMetric, height: size.height)
    }

    override final public var safeAreaInsets: UIEdgeInsets {
        .zero
    }

    @preconcurrency
    public init(
        _ tip: any Tip, arrowEdge: Edge? = nil,
        actionHandler: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) {
        super.init(frame: .zero)
        start(tip, arrowEdge, actionHandler)
    }

    @_disfavoredOverload
    @preconcurrency
    public init(
        _ tip: some Tip, arrowEdge: Edge? = nil,
        actionHandler: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) {
        super.init(frame: .zero)
        start(tip, arrowEdge, actionHandler)
    }

    public required dynamic init?(coder: NSCoder) {
        nil
    }

    private func start(
        _ tip: any Tip, _ arrowEdge: Edge?, _ actionHandler: @escaping @MainActor @Sendable (Tips.Action) -> Void
    ) {
        host.tip = tip
        host.arrowEdge = arrowEdge
        host.action = actionHandler
        host.resized = { [weak self] in
            self?.invalidateIntrinsicContentSize()
            self?.setNeedsLayout()
        }
    }

    private func change(_ set: (inout TipLook) -> Void) {
        set(&host.look)
        host.refresh()
    }

    override final public func didMoveToSuperview() {
        super.didMoveToSuperview()
        if superview != nil {
            host.attach(to: self)
        } else {
            host.release()
        }
    }

    override final public func layoutSubviews() {
        super.layoutSubviews()
        let height = host.size(fitting: bounds.width).height
        if host.view.frame.size != CGSize(width: bounds.width, height: height) {
            host.view.frame = CGRect(x: 0, y: 0, width: bounds.width, height: height)
            invalidateIntrinsicContentSize()
        }
    }

    override final public func sizeThatFits(_ size: CGSize) -> CGSize {
        host.size(fitting: size.width)
    }

    override final public func updateConstraints() {
        super.updateConstraints()
    }
}

private final class PopoverWatcher: NSObject, UIPopoverPresentationControllerDelegate {
    var closed: (() -> Void)?

    func adaptivePresentationStyle(for controller: UIPresentationController) -> UIModalPresentationStyle {
        .none
    }

    func adaptivePresentationStyle(
        for controller: UIPresentationController, traitCollection: UITraitCollection
    ) -> UIModalPresentationStyle {
        .none
    }

    func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
        closed?()
    }
}

@objc @MainActor final public class TipUIPopoverViewController: UIViewController {
    private let host = TipHost()
    private let watcher = PopoverWatcher()
    private var color: UIColor?
    private weak var item: (any UIPopoverPresentationControllerSourceItem)?

    final public var backgroundColor: UIColor? {
        get { color }
        set {
            color = newValue
            viewIfLoaded?.backgroundColor = newValue
            popoverPresentationController?.backgroundColor = newValue
        }
    }

    final public var backgroundStyle: any ShapeStyle {
        get { host.look.background ?? AnyShapeStyle(Color.clear) }
        set { change { $0.background = AnyShapeStyle(newValue) } }
    }

    final public var imageSize: CGSize {
        get { host.look.imageSize ?? CGSize(width: 38, height: 38) }
        set { change { $0.imageSize = newValue } }
    }

    final public var imageStyle: (any ShapeStyle)? {
        get { host.look.imageStyles.first }
        set { change { $0.imageStyles = newValue.map { [AnyShapeStyle($0)] } ?? [] } }
    }

    final public var viewStyle: any TipViewStyle {
        get { host.look.style ?? MiniTipViewStyle.miniTip }
        set { change { $0.style = newValue } }
    }

    final public var presentationDelegate: (any UIPopoverPresentationControllerDelegate)?

    final public var sourceItem: (any UIPopoverPresentationControllerSourceItem)? {
        get { item }
        set {
            item = newValue
            popoverPresentationController?.sourceItem = newValue
        }
    }

    override final public var popoverPresentationController: UIPopoverPresentationController? {
        super.popoverPresentationController
    }

    @preconcurrency
    public convenience init(
        _ tip: any Tip, sourceItem: any UIPopoverPresentationControllerSourceItem,
        actionHandler: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) {
        self.init(nibName: nil, bundle: nil)
        start(tip, sourceItem, actionHandler)
    }

    @_disfavoredOverload
    @preconcurrency
    public convenience init(
        _ tip: some Tip, sourceItem: any UIPopoverPresentationControllerSourceItem,
        actionHandler: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) {
        self.init(nibName: nil, bundle: nil)
        start(tip, sourceItem, actionHandler)
    }

    public override dynamic init(nibName nibNameOrNil: String?, bundle nibBundleOrNil: Bundle?) {
        super.init(nibName: nibNameOrNil, bundle: nibBundleOrNil)
        modalPresentationStyle = .popover
    }

    public required dynamic init?(coder: NSCoder) {
        super.init(coder: coder)
        modalPresentationStyle = .popover
    }

    private func start(
        _ tip: any Tip, _ sourceItem: any UIPopoverPresentationControllerSourceItem,
        _ actionHandler: @escaping @MainActor @Sendable (Tips.Action) -> Void
    ) {
        host.tip = tip
        host.inPopover = true
        host.action = actionHandler
        item = sourceItem
        host.resized = { [weak self] in
            guard let self else { return }
            if let tip = self.host.tip, tip.status != .available, self.presentingViewController != nil {
                self.dismiss(animated: true)
            } else {
                self.viewIfLoaded?.setNeedsLayout()
            }
        }
        watcher.closed = { [weak self] in
            self?.host.tip?.invalidate(reason: .tipClosed)
        }
        popoverPresentationController?.delegate = watcher
        popoverPresentationController?.sourceItem = sourceItem
        preferredContentSize = host.size(fitting: 320)
    }

    private func change(_ set: (inout TipLook) -> Void) {
        set(&host.look)
        host.refresh()
    }

    override final public func loadView() {
        view = UIView(frame: CGRect(x: 0, y: 0, width: 320, height: 100))
    }

    override final public func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = color
        host.attach(to: view)
    }

    override final public func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let size = host.size(fitting: 320)
        host.view.frame = CGRect(origin: CGPoint(x: 0, y: view.safeAreaInsets.top), size: size)
        preferredContentSize = size
    }

    override final public func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        popoverPresentationController?.delegate = presentationDelegate ?? watcher
        preferredContentSize = host.size(fitting: 320)
    }

    override final public func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if let tip = host.tip {
            TipStore.shared.disappeared(tip.id)
        }
    }
}
