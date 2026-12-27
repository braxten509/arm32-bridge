// The extra data a passkey can carry: a large blob and keys made from the passkey.
//
// Used by games that sign in with passkeys and ask for these extras.
// Uses CryptoKit's symmetric keys.
//
// Main parts, in order: large blob inputs and outputs, key inputs and outputs, and their bundles.

@_exported import AuthenticationServices
import CryptoKit
import Foundation

public struct ASAuthorizationPublicKeyCredentialLargeBlobAssertionInput {
    public enum Operation {
        case read
        case write(Data)
    }

    public var operation: ASAuthorizationPublicKeyCredentialLargeBlobAssertionInput.Operation

    public static var read: ASAuthorizationPublicKeyCredentialLargeBlobAssertionInput {
        ASAuthorizationPublicKeyCredentialLargeBlobAssertionInput(operation: .read)
    }

    public static func write(_ data: Data) -> ASAuthorizationPublicKeyCredentialLargeBlobAssertionInput {
        ASAuthorizationPublicKeyCredentialLargeBlobAssertionInput(operation: .write(data))
    }
}

public struct ASAuthorizationPublicKeyCredentialLargeBlobRegistrationInput {
    public enum SupportRequirement {
        case required
        case preferred
    }

    public var supportRequirement: ASAuthorizationPublicKeyCredentialLargeBlobRegistrationInput.SupportRequirement

    public static var supportRequired: ASAuthorizationPublicKeyCredentialLargeBlobRegistrationInput {
        ASAuthorizationPublicKeyCredentialLargeBlobRegistrationInput(supportRequirement: .required)
    }

    public static var supportPreferred: ASAuthorizationPublicKeyCredentialLargeBlobRegistrationInput {
        ASAuthorizationPublicKeyCredentialLargeBlobRegistrationInput(supportRequirement: .preferred)
    }
}

public struct ASAuthorizationPublicKeyCredentialLargeBlobAssertionOutput {
    public enum OperationResult {
        case read(data: Data?)
        case write(success: Bool)
    }

    public var result: ASAuthorizationPublicKeyCredentialLargeBlobAssertionOutput.OperationResult

    public static func read(data: Data?) -> ASAuthorizationPublicKeyCredentialLargeBlobAssertionOutput {
        ASAuthorizationPublicKeyCredentialLargeBlobAssertionOutput(result: .read(data: data))
    }

    public static func write(success: Bool) -> ASAuthorizationPublicKeyCredentialLargeBlobAssertionOutput {
        ASAuthorizationPublicKeyCredentialLargeBlobAssertionOutput(result: .write(success: success))
    }
}

public struct ASAuthorizationPublicKeyCredentialLargeBlobRegistrationOutput {
    public var isSupported: Bool

    public static var supported: ASAuthorizationPublicKeyCredentialLargeBlobRegistrationOutput {
        ASAuthorizationPublicKeyCredentialLargeBlobRegistrationOutput(isSupported: true)
    }

    public static var unsupported: ASAuthorizationPublicKeyCredentialLargeBlobRegistrationOutput {
        ASAuthorizationPublicKeyCredentialLargeBlobRegistrationOutput(isSupported: false)
    }
}

public struct ASAuthorizationPublicKeyCredentialPRFAssertionInput {
    public struct InputValues {
        public var saltInput1: Data
        public var saltInput2: Data?

        public init(saltInput1: Data, saltInput2: Data? = nil) {
            self.saltInput1 = saltInput1
            self.saltInput2 = saltInput2
        }

        public static func saltInput1(
            _ saltInput1: Data, saltInput2: Data? = nil
        ) -> ASAuthorizationPublicKeyCredentialPRFAssertionInput.InputValues {
            InputValues(saltInput1: saltInput1, saltInput2: saltInput2)
        }
    }

    public let inputValues: ASAuthorizationPublicKeyCredentialPRFAssertionInput.InputValues?
    public let perCredentialInputValues: [Data: ASAuthorizationPublicKeyCredentialPRFAssertionInput.InputValues]?

    public static func inputValues(
        _ inputValues: ASAuthorizationPublicKeyCredentialPRFAssertionInput.InputValues,
        perCredentialInputValues: [Data: ASAuthorizationPublicKeyCredentialPRFAssertionInput.InputValues]? = nil
    ) -> ASAuthorizationPublicKeyCredentialPRFAssertionInput {
        ASAuthorizationPublicKeyCredentialPRFAssertionInput(
            inputValues: inputValues, perCredentialInputValues: perCredentialInputValues)
    }

    public static func perCredentialInputValues(
        _ perCredentialInputValues: [Data: ASAuthorizationPublicKeyCredentialPRFAssertionInput.InputValues]
    ) -> ASAuthorizationPublicKeyCredentialPRFAssertionInput {
        ASAuthorizationPublicKeyCredentialPRFAssertionInput(
            inputValues: nil, perCredentialInputValues: perCredentialInputValues)
    }
}

public struct ASAuthorizationPublicKeyCredentialPRFAssertionOutput {
    public let first: SymmetricKey
    public let second: SymmetricKey?

    public init(first: SymmetricKey, second: SymmetricKey?) {
        self.first = first
        self.second = second
    }
}

public struct ASAuthorizationPublicKeyCredentialPRFRegistrationInput {
    public typealias InputValues = ASAuthorizationPublicKeyCredentialPRFAssertionInput.InputValues

    public let shouldCheckForSupport: Bool
    public let inputValues: ASAuthorizationPublicKeyCredentialPRFRegistrationInput.InputValues?

    public static var checkForSupport: ASAuthorizationPublicKeyCredentialPRFRegistrationInput {
        ASAuthorizationPublicKeyCredentialPRFRegistrationInput(shouldCheckForSupport: true, inputValues: nil)
    }

    public static func inputValues(
        _ inputValues: ASAuthorizationPublicKeyCredentialPRFRegistrationInput.InputValues
    ) -> ASAuthorizationPublicKeyCredentialPRFRegistrationInput {
        ASAuthorizationPublicKeyCredentialPRFRegistrationInput(shouldCheckForSupport: false, inputValues: inputValues)
    }
}

public struct ASAuthorizationPublicKeyCredentialPRFRegistrationOutput {
    public let isSupported: Bool
    public let first: SymmetricKey?
    public let second: SymmetricKey?

    public init(first: SymmetricKey, second: SymmetricKey?) {
        isSupported = true
        self.first = first
        self.second = second
    }

    private init(isSupported: Bool) {
        self.isSupported = isSupported
        first = nil
        second = nil
    }

    public static var supported: ASAuthorizationPublicKeyCredentialPRFRegistrationOutput {
        ASAuthorizationPublicKeyCredentialPRFRegistrationOutput(isSupported: true)
    }

    public static var unsupported: ASAuthorizationPublicKeyCredentialPRFRegistrationOutput {
        ASAuthorizationPublicKeyCredentialPRFRegistrationOutput(isSupported: false)
    }
}

public struct ASPasskeyAssertionCredentialExtensionInput {
    public private(set) var largeBlob: ASAuthorizationPublicKeyCredentialLargeBlobAssertionInput?
    public private(set) var prf: ASAuthorizationPublicKeyCredentialPRFAssertionInput?

    public init(
        largeBlob: ASAuthorizationPublicKeyCredentialLargeBlobAssertionInput? = nil,
        prf: ASAuthorizationPublicKeyCredentialPRFAssertionInput? = nil
    ) {
        self.largeBlob = largeBlob
        self.prf = prf
    }
}

public struct ASPasskeyAssertionCredentialExtensionOutput {
    public private(set) var largeBlob: ASAuthorizationPublicKeyCredentialLargeBlobAssertionOutput?
    public private(set) var prf: ASAuthorizationPublicKeyCredentialPRFAssertionOutput?

    public init(
        largeBlob: ASAuthorizationPublicKeyCredentialLargeBlobAssertionOutput? = nil,
        prf: ASAuthorizationPublicKeyCredentialPRFAssertionOutput? = nil
    ) {
        self.largeBlob = largeBlob
        self.prf = prf
    }
}

public struct ASPasskeyRegistrationCredentialExtensionInput {
    public private(set) var largeBlob: ASAuthorizationPublicKeyCredentialLargeBlobRegistrationInput?
    public private(set) var prf: ASAuthorizationPublicKeyCredentialPRFRegistrationInput?
}

public struct ASPasskeyRegistrationCredentialExtensionOutput {
    public private(set) var largeBlob: ASAuthorizationPublicKeyCredentialLargeBlobRegistrationOutput?
    public private(set) var prf: ASAuthorizationPublicKeyCredentialPRFRegistrationOutput?

    public init(
        largeBlob: ASAuthorizationPublicKeyCredentialLargeBlobRegistrationOutput? = nil,
        prf: ASAuthorizationPublicKeyCredentialPRFRegistrationOutput? = nil
    ) {
        self.largeBlob = largeBlob
        self.prf = prf
    }
}

public enum ASPasskeyCredentialExtensionInput {
    case none
    case assertion(ASPasskeyAssertionCredentialExtensionInput)
    case registration(ASPasskeyRegistrationCredentialExtensionInput)
}
