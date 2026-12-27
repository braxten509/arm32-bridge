// Lays out the picture, texts and buttons of a content view with stacks and constraints.
//
// Used by the list content view and the unavailable content view.
// Uses UIKit labels, image views, buttons, stack views and layout anchors.
//
// Main parts, in order: the described parts, drawing, then the single views.

import Foundation
import ObjectiveC

struct ContentText {
    var plain: String?
    var styled: NSAttributedString?
    var font: UIFont
    var color: UIColor
    var alignment: NSTextAlignment = .natural
    var numberOfLines = 0
    var lineBreakMode: NSLineBreakMode = .byWordWrapping
    var adjustsFontSizeToFitWidth = false
    var minimumScaleFactor: CGFloat = 0
    var adjustsFontForContentSizeCategory = true

    var isEmpty: Bool { plain == nil && styled == nil }
}

struct ContentPicture {
    var image: UIImage?
    var tintColor: UIColor?
    var cornerRadius: CGFloat
    var maximumSize: CGSize
    var reservedSize: CGSize = .zero
    var strokeColor: UIColor?
    var strokeWidth: CGFloat = 0
    var ignoresInvertColors: Bool
    var symbolConfiguration: UIImage.SymbolConfiguration?
}

struct ContentButton {
    var configuration: UIButton.Configuration
    var action: UIAction?
    var menu: UIMenu?
    var isEnabled: Bool
    var role: UIButton.Role
}

struct ContentLayout {
    var picture: ContentPicture
    var texts: [ContentText]
    var buttons: [ContentButton] = []
    var margins: NSDirectionalEdgeInsets
    var vertical: Bool
    var sideBySide = false
    var pictureSpacing: CGFloat
    var textSpacing: CGFloat
    var buttonSpacing: CGFloat = 0
    var buttonsGap: CGFloat = 0
    var alignment: UIStackView.Alignment
}

private var drawnKey: UInt8 = 0

@MainActor func drawContent(_ layout: ContentLayout, in host: UIView) {
    (objc_getAssociatedObject(host, &drawnKey) as? UIView)?.removeFromSuperview()
    let outer = UIStackView()
    outer.axis = layout.vertical ? .vertical : .horizontal
    outer.alignment = layout.alignment
    outer.spacing = layout.pictureSpacing
    if layout.picture.image != nil { outer.addArrangedSubview(pictureView(layout.picture)) }

    let labels = layout.texts.filter { !$0.isEmpty }.map { label($0) }
    if !labels.isEmpty {
        let texts = UIStackView(arrangedSubviews: labels)
        texts.axis = layout.sideBySide ? .horizontal : .vertical
        texts.alignment = layout.sideBySide ? .firstBaseline : (layout.vertical ? .center : .leading)
        texts.distribution = layout.sideBySide ? .equalSpacing : .fill
        texts.spacing = layout.textSpacing
        outer.addArrangedSubview(texts)
    }

    for (index, part) in layout.buttons.enumerated() {
        let view = button(part)
        if let last = outer.arrangedSubviews.last {
            outer.setCustomSpacing(index == 0 ? layout.buttonSpacing : layout.buttonsGap, after: last)
        }
        outer.addArrangedSubview(view)
    }

    outer.translatesAutoresizingMaskIntoConstraints = false
    host.addSubview(outer)
    let margins = layout.margins
    var constraints = [
        outer.leadingAnchor.constraint(greaterThanOrEqualTo: host.leadingAnchor, constant: margins.leading),
        outer.trailingAnchor.constraint(lessThanOrEqualTo: host.trailingAnchor, constant: -margins.trailing),
        outer.topAnchor.constraint(greaterThanOrEqualTo: host.topAnchor, constant: margins.top),
        outer.bottomAnchor.constraint(lessThanOrEqualTo: host.bottomAnchor, constant: -margins.bottom),
        outer.centerYAnchor.constraint(equalTo: host.centerYAnchor),
    ]
    if layout.vertical {
        constraints.append(outer.centerXAnchor.constraint(equalTo: host.centerXAnchor))
    } else {
        constraints.append(outer.leadingAnchor.constraint(equalTo: host.leadingAnchor, constant: margins.leading))
    }
    if layout.sideBySide {
        constraints.append(outer.trailingAnchor.constraint(equalTo: host.trailingAnchor, constant: -margins.trailing))
    }
    NSLayoutConstraint.activate(constraints)
    objc_setAssociatedObject(host, &drawnKey, outer, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
}

@MainActor private func label(_ text: ContentText) -> UILabel {
    let label = UILabel()
    label.font = text.font
    label.textColor = text.color
    label.textAlignment = text.alignment
    label.numberOfLines = text.numberOfLines
    label.lineBreakMode = text.lineBreakMode
    label.adjustsFontSizeToFitWidth = text.adjustsFontSizeToFitWidth
    label.minimumScaleFactor = text.minimumScaleFactor
    label.adjustsFontForContentSizeCategory = text.adjustsFontForContentSizeCategory
    if let styled = text.styled { label.attributedText = styled } else { label.text = text.plain }
    return label
}

@MainActor private func pictureView(_ picture: ContentPicture) -> UIImageView {
    let view = UIImageView(image: picture.image)
    view.contentMode = .scaleAspectFit
    view.tintColor = picture.tintColor
    view.preferredSymbolConfiguration = picture.symbolConfiguration
    view.accessibilityIgnoresInvertColors = picture.ignoresInvertColors
    view.layer.cornerRadius = picture.cornerRadius
    view.clipsToBounds = picture.cornerRadius > 0
    view.layer.borderWidth = picture.strokeWidth
    view.layer.borderColor = picture.strokeColor?.cgColor
    if picture.maximumSize.width > 0 {
        view.widthAnchor.constraint(lessThanOrEqualToConstant: picture.maximumSize.width).isActive = true
    }
    if picture.maximumSize.height > 0 {
        view.heightAnchor.constraint(lessThanOrEqualToConstant: picture.maximumSize.height).isActive = true
    }
    if picture.reservedSize.width > 0 {
        view.widthAnchor.constraint(equalToConstant: picture.reservedSize.width).isActive = true
    }
    if picture.reservedSize.height > 0 {
        view.heightAnchor.constraint(equalToConstant: picture.reservedSize.height).isActive = true
    }
    return view
}

@MainActor private func button(_ part: ContentButton) -> UIButton {
    let button = UIButton(configuration: part.configuration, primaryAction: part.action)
    button.configuration = part.configuration
    button.isEnabled = part.isEnabled
    button.role = part.role
    if let menu = part.menu {
        button.menu = menu
        button.showsMenuAsPrimaryAction = part.action == nil
    }
    return button
}
