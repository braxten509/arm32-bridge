// Turns errors and blocked dismissals into dialog requests.
//
// Used by alert and dismissal confirmation modifiers.
// Uses alert actions and the presentation settings of a sheet.
//
// Main parts, in order: error alerts, dismissal options, and their actions.

import Foundation
import UIKit

extension View {
    nonisolated public func alert<Failure: LocalizedError, Actions: View>(
        isPresented: Binding<Bool>, error: Failure?, @ViewBuilder actions: () -> Actions
    ) -> some View {
        return alert(isPresented: isPresented, error: error, actions: { _ in actions() }) { error in
            if let detail = error.recoverySuggestion ?? error.failureReason { Text(verbatim: detail) }
        }
    }

    nonisolated public func alert<Failure: LocalizedError, Actions: View, Message: View>(
        isPresented: Binding<Bool>, error: Failure?, @ViewBuilder actions: (Failure) -> Actions,
        @ViewBuilder message: (Failure) -> Message
    ) -> some View {
        let failure = isPresented.wrappedValue ? error : nil
        return presentDialog(
            title: failure.map { Text(verbatim: $0.errorDescription ?? $0.localizedDescription) },
            identity: failure.map { _ in AnyHashable(true) }, isSheet: false,
            actions: failure.map(actions), message: failure.map(message),
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func alert<Failure: Error, Actions: View>(
        error: Binding<Failure?>, @ViewBuilder actions: () -> Actions
    ) -> some View {
        return alert(error: error, actions: { _ in actions() }) { failure in
            if let reason = (failure as? LocalizedError)?.recoverySuggestion { Text(verbatim: reason) }
        }
    }

    nonisolated public func alert<Failure: Error, Actions: View, Message: View>(
        error: Binding<Failure?>, @ViewBuilder actions: (Failure) -> Actions,
        @ViewBuilder message: (Failure) -> Message
    ) -> some View {
        let failure = error.wrappedValue
        return presentDialog(
            title: failure.map { Text(verbatim: $0.localizedDescription) },
            identity: failure.map { _ in AnyHashable(true) }, isSheet: false,
            actions: failure.map(actions), message: failure.map(message),
            clear: { error.wrappedValue = nil })
    }

    nonisolated public func dismissalConfirmationDialog<Actions: View>(
        _ title: Text, shouldPresent: Bool, @ViewBuilder actions: () -> Actions
    ) -> some View {
        return dismissalConfirmationDialog(title, shouldPresent: shouldPresent, actions: actions) { EmptyView() }
    }

    nonisolated public func dismissalConfirmationDialog<Actions: View>(
        _ titleKey: LocalizedStringKey, shouldPresent: Bool, @ViewBuilder actions: () -> Actions
    ) -> some View {
        return dismissalConfirmationDialog(Text(titleKey), shouldPresent: shouldPresent, actions: actions)
    }

    nonisolated public func dismissalConfirmationDialog<Title: StringProtocol, Actions: View>(
        _ title: Title, shouldPresent: Bool, @ViewBuilder actions: () -> Actions
    ) -> some View {
        return dismissalConfirmationDialog(Text(title), shouldPresent: shouldPresent, actions: actions)
    }

    nonisolated public func dismissalConfirmationDialog<Actions: View, Message: View>(
        _ title: Text, shouldPresent: Bool, @ViewBuilder actions: () -> Actions, @ViewBuilder message: () -> Message
    ) -> some View {
        return modifier(DismissalConfirmation(
            title: title, enabled: shouldPresent, actions: actions(), message: message()))
    }

    nonisolated public func dismissalConfirmationDialog<Actions: View, Message: View>(
        _ titleKey: LocalizedStringKey, shouldPresent: Bool,
        @ViewBuilder actions: () -> Actions, @ViewBuilder message: () -> Message
    ) -> some View {
        return dismissalConfirmationDialog(
            Text(titleKey), shouldPresent: shouldPresent, actions: actions, message: message)
    }

    nonisolated public func dismissalConfirmationDialog<Title: StringProtocol, Actions: View, Message: View>(
        _ title: Title, shouldPresent: Bool, @ViewBuilder actions: () -> Actions, @ViewBuilder message: () -> Message
    ) -> some View {
        return dismissalConfirmationDialog(
            Text(title), shouldPresent: shouldPresent, actions: actions, message: message)
    }
}

private nonisolated struct DismissalConfirmation<Actions: View, Message: View>: ViewModifier {
    let title: Text
    let enabled: Bool
    let actions: Actions
    let message: Message
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return onMain {
            let value = modifier.value
            let shown = body(_Graph(), inputs)
            guard value.enabled else { return shown }
            let actions = make(value.actions.buttonStyle(PresentedDialogButtonStyle()), "dismissal actions", inputs)
            return shown.telling(SheetOptionsKey.self) { values in
                let update: (inout SheetOptions) -> Void = { options in
                    options.confirmDismissal = { owner in
                        let environment = inputs.environment
                        let message = presentationLabelPart(Text.self, in: value.message)
                        let dialog = UIAlertController(
                            title: value.title._resolveText(in: environment),
                            message: message?._resolveText(in: environment), preferredStyle: .actionSheet)
                        let buttons = actions.preference(DialogButtonsKey.self)
                        for button in buttons where button.style != .cancel {
                            dialog.addAction(UIAlertAction(
                                title: button.label._resolveText(in: environment), style: button.style
                            ) { _ in button.action?() })
                        }
                        let cancel = buttons.first(where: { $0.style == .cancel }) ?? .cancel()
                        dialog.addAction(UIAlertAction(
                            title: cancel.label._resolveText(in: environment), style: .cancel
                        ) { _ in cancel.action?() })
                        dialog.popoverPresentationController?.sourceView = owner.view
                        dialog.popoverPresentationController?.sourceRect = owner.view.bounds
                        if owner.presentedViewController == nil { owner.present(dialog, animated: true) }
                    }
                }
                return values + [Kept(value: [update])]
            }
        }
    }
}
