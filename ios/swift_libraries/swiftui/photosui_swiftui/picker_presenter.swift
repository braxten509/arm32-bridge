// Shows the phone's photo picker over a view and writes the choice into the program's binding.
//
// Used by `PhotosPicker` and the `photosPicker` modifiers.
// Uses PhotosUI's picker screen; closing it without a choice leaves the selection as it was. Only
// the picker now wanted may come up or change the selection.
//
// Main parts, in order: the empty controller, its delegate, and setting up the picker.

import Foundation
import SwiftUI
import UIKit

/// An empty controller behind the view, over which the picker comes up.
struct PickerPresenter: UIViewControllerRepresentable {
    let isPresented: Binding<Bool>
    let request: PickerRequest
    let settings: PickerSettings

    @MainActor final class Coordinator: NSObject, PHPickerViewControllerDelegate {
        var isPresented: Binding<Bool>?
        var request: PickerRequest?
        var settings = PickerSettings()
        weak var picker: PHPickerViewController?

        // Puts `made` on the screen, unless it is no longer the one wanted by the time this runs.
        func open(_ made: PHPickerViewController, over controller: UIViewController) {
            // The controller may only now be on its way onto the screen itself.
            DispatchQueue.main.async { [weak self, weak controller] in
                guard let self, self.picker === made else { return }
                guard let controller, self.isPresented?.wrappedValue == true else {
                    self.picker = nil
                    return
                }
                // An earlier picker still on its way off would keep this one from coming up.
                if let old = controller.presentedViewController as? PHPickerViewController, old !== made {
                    old.dismiss(animated: false) { [weak self, weak controller] in
                        if let controller { self?.open(made, over: controller) }
                    }
                } else {
                    controller.present(made, animated: true)
                }
            }
        }

        func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
            // A picker that was closed or replaced has nothing more to say.
            guard picker === self.picker, isPresented?.wrappedValue == true else {
                picker.dismiss(animated: true)
                return
            }
            let items = results.map { PhotosPickerItem($0) }
            if !items.isEmpty {
                request?.single?.wrappedValue = items.first
                request?.several?.wrappedValue = items
            }
            guard !settings.staysAfterChoice else { return }
            isPresented?.wrappedValue = false
            self.picker = nil
            picker.dismiss(animated: true)
        }

        func pickerDidPerformPrimaryAction(_ picker: PHPickerViewController) {
            settings.primaryAction?()
        }

        func pickerDidPerformSecondaryAction(_ picker: PHPickerViewController) {
            settings.secondaryAction?()
        }
    }

    func makeCoordinator() -> Coordinator { return Coordinator() }

    func makeUIViewController(context: Context) -> UIViewController { return UIViewController() }

    func updateUIViewController(_ controller: UIViewController, context: Context) {
        let coordinator = context.coordinator
        (coordinator.isPresented, coordinator.request, coordinator.settings) = (isPresented, request, settings)
        guard isPresented.wrappedValue else {
            coordinator.picker?.dismiss(animated: true)
            coordinator.picker = nil
            return
        }
        guard coordinator.picker == nil else { return }
        let picker = PHPickerViewController(configuration: configuration)
        picker.delegate = coordinator
        coordinator.picker = picker
        coordinator.open(picker, over: controller)
    }

    private var configuration: PHPickerConfiguration {
        var configuration = request.library.map { PHPickerConfiguration(photoLibrary: $0) } ?? PHPickerConfiguration()
        configuration.filter = request.filter
        configuration.selectionLimit = request.limit
        configuration.minimumSelectionLimit = request.minimum
        switch request.encoding.number {
        case 1: configuration.preferredAssetRepresentationMode = .current
        case 2: configuration.preferredAssetRepresentationMode = .compatible
        default: configuration.preferredAssetRepresentationMode = .automatic
        }
        switch request.behavior.number {
        case 1: configuration.selection = .ordered
        case 2: configuration.selection = .continuous
        case 3: configuration.selection = .continuousAndOrdered
        default: configuration.selection = .default
        }
        if let chosen = request.several?.wrappedValue {
            configuration.preselectedAssetIdentifiers = chosen.compactMap(\.itemIdentifier)
        }
        settings.change(&configuration)
        return configuration
    }
}
