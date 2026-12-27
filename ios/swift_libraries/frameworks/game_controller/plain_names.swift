// The plain text names of a controller's parts, as older programs use them.
//
// Used by games that look an element up by its text.
// Uses the Objective-C name constants.
//
// Main parts, in order: buttons, then pads and sticks.

import Foundation

@_alwaysEmitIntoClient public var GCInputButtonA: String {
    GameController.__GCInputButtonName.a.rawValue
}

@_alwaysEmitIntoClient public var GCInputButtonB: String {
    GameController.__GCInputButtonName.b.rawValue
}

@_alwaysEmitIntoClient public var GCInputButtonX: String {
    GameController.__GCInputButtonName.x.rawValue
}

@_alwaysEmitIntoClient public var GCInputButtonY: String {
    GameController.__GCInputButtonName.y.rawValue
}

@_alwaysEmitIntoClient public var GCInputLeftShoulder: String {
    GameController.__GCInputButtonName.leftShoulder.rawValue
}

@_alwaysEmitIntoClient public var GCInputRightShoulder: String {
    GameController.__GCInputButtonName.rightShoulder.rawValue
}

@_alwaysEmitIntoClient public var GCInputLeftTrigger: String {
    GameController.__GCInputButtonName.leftTrigger.rawValue
}

@_alwaysEmitIntoClient public var GCInputRightTrigger: String {
    GameController.__GCInputButtonName.rightTrigger.rawValue
}

@_alwaysEmitIntoClient public var GCInputLeftThumbstickButton: String {
    GameController.__GCInputButtonName.leftThumbstickButton.rawValue
}

@_alwaysEmitIntoClient public var GCInputRightThumbstickButton: String {
    GameController.__GCInputButtonName.rightThumbstickButton.rawValue
}

@_alwaysEmitIntoClient public var GCInputButtonHome: String {
    GameController.__GCInputButtonName.home.rawValue
}

@_alwaysEmitIntoClient public var GCInputButtonMenu: String {
    GameController.__GCInputButtonName.menu.rawValue
}

@_alwaysEmitIntoClient public var GCInputButtonOptions: String {
    GameController.__GCInputButtonName.options.rawValue
}

@_alwaysEmitIntoClient public var GCInputButtonShare: String {
    GameController.__GCInputButtonName.share.rawValue
}

@_alwaysEmitIntoClient public var GCInputXboxPaddleOne: String {
    GameController.__GCInputButtonName.xboxPaddleOne.rawValue
}

@_alwaysEmitIntoClient public var GCInputXboxPaddleTwo: String {
    GameController.__GCInputButtonName.xboxPaddleTwo.rawValue
}

@_alwaysEmitIntoClient public var GCInputXboxPaddleThree: String {
    GameController.__GCInputButtonName.xboxPaddleThree.rawValue
}

@_alwaysEmitIntoClient public var GCInputXboxPaddleFour: String {
    GameController.__GCInputButtonName.xboxPaddleFour.rawValue
}

@_alwaysEmitIntoClient public var GCInputDualShockTouchpadButton: String {
    GameController.__GCInputButtonName.dualShockTouchpadButton.rawValue
}

@_alwaysEmitIntoClient public var GCInputDirectionPad: String {
    GameController.__GCInputDirectionPadName.directionPad.rawValue
}

@_alwaysEmitIntoClient public var GCInputLeftThumbstick: String {
    GameController.__GCInputDirectionPadName.leftThumbstick.rawValue
}

@_alwaysEmitIntoClient public var GCInputRightThumbstick: String {
    GameController.__GCInputDirectionPadName.rightThumbstick.rawValue
}

@_alwaysEmitIntoClient public var GCInputDualShockTouchpadOne: String {
    GameController.__GCInputDirectionPadName.dualShockTouchpadOne.rawValue
}

@_alwaysEmitIntoClient public var GCInputDualShockTouchpadTwo: String {
    GameController.__GCInputDirectionPadName.dualShockTouchpadTwo.rawValue
}
