// Accepts or turns away a new XPC session on the listening side.
//
// Used by games whose code mentions XPC listeners; an iPhone game cannot start one.
// Uses the session type and its message handlers.
//
// Main parts, in order: peer handlers, acceptance with closures, and acceptance with handlers.

@preconcurrency public protocol XPCPeerHandler: Sendable {
    associatedtype Input
    associatedtype Output
    func handleIncomingRequest(_ input: Input) -> Output?
    func handleCancellation(error: XPCRichError)
}

extension XPCPeerHandler {
    public func handleCancellation(error: XPCRichError) {}
}

public class XPCListener: @unchecked Sendable {
    public class IncomingSessionRequest {
        public struct Decision {
            let session: XPCSession?
        }

        init() {}

        private func newSession(
            _ cancellationHandler: (@Sendable (XPCRichError) -> Void)?
        ) -> XPCSession {
            let session = XPCSession()
            if let cancellationHandler { session.setCancellationHandler(cancellationHandler) }
            return session
        }

        @preconcurrency public func accept(
            incomingMessageHandler: @escaping @Sendable (XPCDictionary) -> XPCDictionary?,
            cancellationHandler: (@Sendable (XPCRichError) -> Void)? = nil
        ) -> Decision {
            let session = newSession(cancellationHandler)
            session.setIncomingMessageHandler(incomingMessageHandler)
            return Decision(session: session)
        }

        @preconcurrency public func accept<Message: Decodable>(
            incomingMessageHandler: @escaping @Sendable (Message) -> (any Encodable)?,
            cancellationHandler: (@Sendable (XPCRichError) -> Void)? = nil
        ) -> Decision {
            let session = newSession(cancellationHandler)
            session.setIncomingMessageHandler(incomingMessageHandler)
            return Decision(session: session)
        }

        @preconcurrency public func accept(
            incomingMessageHandler: @escaping @Sendable (XPCReceivedMessage) -> (any Encodable)?,
            cancellationHandler: (@Sendable (XPCRichError) -> Void)? = nil
        ) -> Decision {
            let session = newSession(cancellationHandler)
            session.setIncomingMessageHandler(incomingMessageHandler)
            return Decision(session: session)
        }

        @preconcurrency public func accept(
            incomingMessageHandler: @escaping @Sendable (XPCDictionary) -> XPCDictionary?,
            cancellationHandler: (@Sendable (XPCRichError) -> Void)? = nil
        ) -> (Decision, XPCSession) {
            let session = newSession(cancellationHandler)
            session.setIncomingMessageHandler(incomingMessageHandler)
            return (Decision(session: session), session)
        }

        @preconcurrency public func accept<Message: Decodable>(
            incomingMessageHandler: @escaping @Sendable (Message) -> (any Encodable)?,
            cancellationHandler: (@Sendable (XPCRichError) -> Void)? = nil
        ) -> (Decision, XPCSession) {
            let session = newSession(cancellationHandler)
            session.setIncomingMessageHandler(incomingMessageHandler)
            return (Decision(session: session), session)
        }

        @preconcurrency public func accept(
            incomingMessageHandler: @escaping @Sendable (XPCReceivedMessage) -> (any Encodable)?,
            cancellationHandler: (@Sendable (XPCRichError) -> Void)? = nil
        ) -> (Decision, XPCSession) {
            let session = newSession(cancellationHandler)
            session.setIncomingMessageHandler(incomingMessageHandler)
            return (Decision(session: session), session)
        }

        public func accept<Handler: XPCPeerHandler>(
            _ inactiveSessionHandler: (XPCSession) -> Handler
        ) -> Decision where Handler.Input == XPCDictionary, Handler.Output == XPCDictionary {
            let session = XPCSession()
            let handler = inactiveSessionHandler(session)
            session.setIncomingMessageHandler { (message: XPCDictionary) -> XPCDictionary? in
                handler.handleIncomingRequest(message)
            }
            session.setCancellationHandler { handler.handleCancellation(error: $0) }
            return Decision(session: session)
        }

        public func accept<Handler: XPCPeerHandler>(
            _ inactiveSessionHandler: (XPCSession) -> Handler
        ) -> Decision where Handler.Input: Decodable, Handler.Output == any Encodable {
            let session = XPCSession()
            let handler = inactiveSessionHandler(session)
            session.setIncomingMessageHandler { (message: Handler.Input) -> (any Encodable)? in
                handler.handleIncomingRequest(message)
            }
            session.setCancellationHandler { handler.handleCancellation(error: $0) }
            return Decision(session: session)
        }

        public func accept<Handler: XPCPeerHandler>(
            _ inactiveSessionHandler: (XPCSession) -> Handler
        ) -> Decision where Handler.Input == XPCReceivedMessage, Handler.Output == any Encodable {
            let session = XPCSession()
            let handler = inactiveSessionHandler(session)
            session.setIncomingMessageHandler { (message: XPCReceivedMessage) -> (any Encodable)? in
                handler.handleIncomingRequest(message)
            }
            session.setCancellationHandler { handler.handleCancellation(error: $0) }
            return Decision(session: session)
        }

        public func reject(reason: String) -> Decision { Decision(session: nil) }
    }

    init() {}
}
