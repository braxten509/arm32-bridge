// Tips as a collection view's cell or header.
//
// Used by UIKit apps that list a tip among their items.
// Uses the shared tip host.
//
// Main parts, in order: the cell, then the reusable view.

import Foundation
import SwiftUI
import UIKit

@objc @MainActor final public class TipUICollectionViewCell: UICollectionViewCell {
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

    @discardableResult
    @preconcurrency
    final public func configureTip(
        _ tip: any Tip, arrowEdge: Edge? = nil,
        actionHandler: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) -> Self {
        host.tip = tip
        host.arrowEdge = arrowEdge
        host.action = actionHandler
        host.resized = { [weak self] in self?.invalidateIntrinsicContentSize() }
        host.attach(to: contentView)
        setNeedsLayout()
        return self
    }

    @discardableResult
    @_disfavoredOverload
    @preconcurrency
    final public func configureTip(
        _ tip: some Tip, arrowEdge: Edge? = nil,
        actionHandler: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) -> Self {
        configureTip(tip as any Tip, arrowEdge: arrowEdge, actionHandler: actionHandler)
    }

    public override dynamic init(frame: CGRect) {
        super.init(frame: frame)
    }

    public required dynamic init?(coder: NSCoder) {
        super.init(coder: coder)
    }

    private func change(_ set: (inout TipLook) -> Void) {
        set(&host.look)
        host.refresh()
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        host.view.frame = contentView.bounds
    }

    public override func systemLayoutSizeFitting(
        _ targetSize: CGSize, withHorizontalFittingPriority horizontal: UILayoutPriority,
        verticalFittingPriority vertical: UILayoutPriority
    ) -> CGSize {
        host.size(fitting: targetSize.width)
    }
}

@objc @MainActor final public class TipUICollectionReusableView: UICollectionReusableView {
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
        CGSize(width: UIView.noIntrinsicMetric, height: host.size(fitting: bounds.width).height)
    }

    override final public var safeAreaInsets: UIEdgeInsets {
        .zero
    }

    @discardableResult
    @preconcurrency
    final public func configureTip(
        _ tip: any Tip, arrowEdge: Edge? = nil,
        actionHandler: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) -> Self {
        host.tip = tip
        host.arrowEdge = arrowEdge
        host.action = actionHandler
        host.resized = { [weak self] in self?.invalidateIntrinsicContentSize() }
        host.attach(to: self)
        setNeedsLayout()
        return self
    }

    @discardableResult
    @_disfavoredOverload
    @preconcurrency
    final public func configureTip(
        _ tip: some Tip, arrowEdge: Edge? = nil,
        actionHandler: @escaping @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    ) -> Self {
        configureTip(tip as any Tip, arrowEdge: arrowEdge, actionHandler: actionHandler)
    }

    override final public func sizeThatFits(_ size: CGSize) -> CGSize {
        host.size(fitting: size.width)
    }

    public override dynamic init(frame: CGRect) {
        super.init(frame: frame)
    }

    public required dynamic init?(coder: NSCoder) {
        super.init(coder: coder)
    }

    private func change(_ set: (inout TipLook) -> Void) {
        set(&host.look)
        host.refresh()
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        host.view.frame = bounds
    }
}
