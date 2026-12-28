// The UIKit views that lead a person to Siri and the Shortcuts app, and entity pictures made with UIKit.
//
// Used by UIKit apps that advertise their shortcuts.
// Uses UIKit and the styles of the SwiftUI views. Neither Siri nor the Shortcuts app is on this phone: the tip takes
// no room, the button only tells the app.
//
// Main parts, in order: the button to the Shortcuts app, Siri's tip, and the picture of a system symbol.

@_exported import AppIntents
import AppIntents
import UIKit
import _AppIntents_SwiftUI

/// A button that says "Shortcuts". Only the app's own targets hear a tap.
@MainActor public final class ShortcutsUIButton: UIButton {
    public var style: ShortcutsLinkStyle

    public init(style: ShortcutsLinkStyle = .automatic) {
        self.style = style
        super.init(frame: .zero)
        showTitle()
    }

    required init?(coder: NSCoder) {
        style = .automatic
        super.init(coder: coder)
        showTitle()
    }

    private func showTitle() {
        setTitle("Shortcuts", for: .normal)
        setTitleColor(tintColor, for: .normal)
        sizeToFit()
    }

    public override func sizeThatFits(_ size: CGSize) -> CGSize { super.sizeThatFits(size) }

    public override func addTarget(_ target: Any?, action: Selector, for controlEvents: UIControl.Event) {
        super.addTarget(target, action: action, for: controlEvents)
    }
}

/// Siri's tip for an intent. There is no Siri to tell, so it shows nothing.
@MainActor public final class SiriTipUIView: UIView {
    public var style: SiriTipViewStyle
    @objc public dynamic var isPresented: Bool = false
    public var allowsDismissal = true

    public init(style: SiriTipViewStyle = .automatic) {
        self.style = style
        super.init(frame: .zero)
        isHidden = true
    }

    required init?(coder: NSCoder) {
        style = .automatic
        super.init(coder: coder)
        isHidden = true
    }

    public override var intrinsicContentSize: CGSize { .zero }

    public override func sizeThatFits(_ size: CGSize) -> CGSize { .zero }

    public override func didMoveToWindow() { super.didMoveToWindow() }

    public func setIntent<Intent: AppIntent>(intent: Intent) {}
}

extension DisplayRepresentation.Image {
    /// Makes the picture of a system symbol, drawn now if a colour or a configuration is asked for.
    public init?(
        systemName name: String, tintColor: UIColor? = nil, symbolConfiguration: UIImage.SymbolConfiguration? = nil
    ) {
        guard var picture = UIImage(systemName: name, withConfiguration: symbolConfiguration) else { return nil }
        if tintColor == nil, symbolConfiguration == nil {
            self.init(systemName: name, isTemplate: nil)
            return
        }
        if let tintColor { picture = picture.withTintColor(tintColor, renderingMode: .alwaysOriginal) }
        let drawn = UIGraphicsImageRenderer(size: picture.size).pngData { _ in picture.draw(at: .zero) }
        self.init(data: drawn, isTemplate: tintColor == nil)
    }
}
