// The SwiftUI modifier that waits for a save folder to finish syncing.
//
// Used by SwiftUI games before they load their saves.
// Uses the synced directory of this folder.
//
// Main parts, in order: the modifier.

import SwiftUI

extension View {
    @MainActor @preconcurrency public func gameSaveSyncingAlert(
        directory: Binding<GameSaveSyncedDirectory?>, finishedLoading: @escaping @MainActor @Sendable () -> Void
    ) -> some View {
        // Syncing ends at once here, so no alert has time to be needed.
        task(id: directory.wrappedValue?.id) {
            guard let opened = directory.wrappedValue else { return }
            await opened.finishSyncing()
            finishedLoading()
        }
    }
}
