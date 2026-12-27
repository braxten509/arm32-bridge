// Small UIKit entry points built on the underlying Objective-C API.
//
// Used by app delegates, controls, images, and lists.
// Uses UIKit, Foundation, and the C process entry point.
//
// Main parts, in order: app startup, focus, image values, index paths, and controls.

import Foundation
import CoreGraphics
import Darwin

@_silgen_name("UIApplicationMain")
private func runApplication(
    _ argumentCount: Int32, _ arguments: UnsafeMutablePointer<UnsafeMutablePointer<Int8>?>,
    _ principalName: NSString?, _ delegateName: NSString?
) -> Int32

@available(swift, deprecated: 4.2, message: "Pass CommandLine.unsafeArgv instead.")
public func UIApplicationMain(
    _ argc: Int32, _ argv: UnsafeMutablePointer<UnsafeMutablePointer<Int8>>!,
    _ principalClassName: String?, _ delegateClassName: String?
) -> Int32 {
    let arguments = UnsafeMutableRawPointer(argv!).assumingMemoryBound(to: Optional<UnsafeMutablePointer<Int8>>.self)
    return runApplication(argc, arguments, principalClassName as NSString?, delegateClassName as NSString?)
}

extension UIApplicationDelegate {
    @_alwaysEmitIntoClient @MainActor @preconcurrency public static func main() {
        let status = UIApplicationMain(CommandLine.argc, CommandLine.unsafeArgv, nil, NSStringFromClass(Self.self))
        exit(status)
    }
}

extension UIApplication {
    nonisolated public static let openNotificationSettingsURLString = "app-settings:notifications"
}

extension UIFocusEnvironment {
    @MainActor @preconcurrency public func contains(_ environment: any UIFocusEnvironment) -> Bool {
        var current: (any UIFocusEnvironment)? = environment
        while let candidate = current {
            if candidate === self { return true }
            current = candidate.parentFocusEnvironment
        }
        return false
    }
}

extension UIFocusItem {
    @MainActor @preconcurrency public var isFocused: Bool {
        UIFocusSystem.focusSystem(for: self)?.focusedItem === self
    }
}

extension UIImage {
    public var baselineOffsetFromBottom: CGFloat? {
        __hasBaseline ? __baselineOffsetFromBottom : nil
    }
}

extension UIColor: _ExpressibleByColorLiteral {
    @nonobjc required public convenience init(_colorLiteralRed red: Float, green: Float, blue: Float, alpha: Float) {
        self.init(red: CGFloat(red), green: CGFloat(green), blue: CGFloat(blue), alpha: CGFloat(alpha))
    }
}

public typealias _ColorLiteralType = UIColor

extension UIImage: _ExpressibleByImageLiteral {
    required public convenience init(imageLiteralResourceName name: String) {
        self.init(named: name)!
    }
}

public typealias _ImageLiteralType = UIImage

extension IndexPath {
    public init(row: Int, section: Int) { self.init(indexes: [section, row]) }
    public init(item: Int, section: Int) { self.init(indexes: [section, item]) }

    public var section: Int {
        get { self[0] }
        set { self[0] = newValue }
    }

    public var row: Int {
        get { self[1] }
        set { self[1] = newValue }
    }

    public var item: Int {
        get { row }
        set { row = newValue }
    }
}

