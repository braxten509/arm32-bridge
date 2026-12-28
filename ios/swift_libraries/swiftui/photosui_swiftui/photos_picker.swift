// `PhotosPicker`: a button that opens the phone's photo picker and hands back what was chosen.
//
// Used by programs that let the player choose pictures.
// Uses the picker screen of `picker_presenter.swift` and the settings of `picker_modifiers.swift`.
//
// Main parts, in order: what was asked for, the view and its initializers, those with a title,
// those with a range, and the modifiers that open the picker.

import Foundation
import Photos
import SwiftUI

/// What one picker was asked for.
struct PickerRequest {
    var single: Binding<PhotosPickerItem?>?
    var several: Binding<[PhotosPickerItem]>?
    var limit = 1
    var minimum: Int?
    var behavior: PhotosPickerSelectionBehavior = .default
    var filter: PHPickerFilter?
    var encoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic
    var library: PHPhotoLibrary?

    static func one(
        _ selection: Binding<PhotosPickerItem?>, _ filter: PHPickerFilter?,
        _ encoding: PhotosPickerItem.EncodingDisambiguationPolicy, _ library: PHPhotoLibrary?
    ) -> PickerRequest {
        return PickerRequest(single: selection, filter: filter, encoding: encoding, library: library)
    }

    static func many(
        _ selection: Binding<[PhotosPickerItem]>, _ maxSelectionCount: Int?,
        _ behavior: PhotosPickerSelectionBehavior, _ filter: PHPickerFilter?,
        _ encoding: PhotosPickerItem.EncodingDisambiguationPolicy, _ library: PHPhotoLibrary?
    ) -> PickerRequest {
        // A limit of 0 means as many as the player likes.
        return PickerRequest(
            several: selection, limit: maxSelectionCount ?? 0, behavior: behavior, filter: filter,
            encoding: encoding, library: library)
    }

    static func ranged<Range: RangeExpression>(
        _ selection: Binding<[PhotosPickerItem]>, _ range: Range, _ behavior: PhotosPickerSelectionBehavior,
        _ filter: PHPickerFilter?, _ encoding: PhotosPickerItem.EncodingDisambiguationPolicy,
        _ library: PHPhotoLibrary?
    ) -> PickerRequest where Range.Bound == Int {
        let bounds = range.relative(to: 0..<Int.max)
        var request = many(selection, nil, behavior, filter, encoding, library)
        request.minimum = bounds.lowerBound
        request.limit = bounds.upperBound == Int.max ? 0 : bounds.upperBound - 1
        return request
    }
}

@MainActor @preconcurrency public struct PhotosPicker<Label>: View where Label: View {
    private let request: PickerRequest
    private let label: Label
    @State private var isPresented = false
    @Environment(\.photosPickerSettings) private var settings

    private nonisolated init(request: PickerRequest, label: Label) {
        self.request = request
        self.label = label
    }

    @preconcurrency nonisolated public init(
        selection: Binding<PhotosPickerItem?>, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        @ViewBuilder label: @Sendable () -> Label
    ) {
        self.init(request: .one(selection, filter, preferredItemEncoding, nil), label: label())
    }

    @preconcurrency nonisolated public init(
        selection: Binding<[PhotosPickerItem]>, maxSelectionCount: Int? = nil,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        @ViewBuilder label: @Sendable () -> Label
    ) {
        self.init(
            request: .many(selection, maxSelectionCount, selectionBehavior, filter, preferredItemEncoding, nil),
            label: label())
    }

    @preconcurrency nonisolated public init(
        selection: Binding<PhotosPickerItem?>, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        photoLibrary: PHPhotoLibrary, @ViewBuilder label: @Sendable () -> Label
    ) {
        self.init(request: .one(selection, filter, preferredItemEncoding, photoLibrary), label: label())
    }

    @preconcurrency nonisolated public init(
        selection: Binding<[PhotosPickerItem]>, maxSelectionCount: Int? = nil,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        photoLibrary: PHPhotoLibrary, @ViewBuilder label: @Sendable () -> Label
    ) {
        self.init(
            request: .many(
                selection, maxSelectionCount, selectionBehavior, filter, preferredItemEncoding, photoLibrary),
            label: label())
    }

    @MainActor @preconcurrency public var body: some View {
        // The phone's picker is a screen of its own, so the inline styles keep their button too.
        Button { isPresented = true } label: { label }
            .background(PickerPresenter(isPresented: $isPresented, request: request, settings: settings))
    }
}

extension PhotosPicker: Sendable {}

extension PhotosPicker where Label == Text {
    nonisolated public init(
        _ titleKey: LocalizedStringKey, selection: Binding<PhotosPickerItem?>,
        matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic
    ) {
        self.init(request: .one(selection, filter, preferredItemEncoding, nil), label: Text(titleKey))
    }

    @_disfavoredOverload nonisolated public init<S: StringProtocol>(
        _ title: S, selection: Binding<PhotosPickerItem?>, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic
    ) {
        self.init(request: .one(selection, filter, preferredItemEncoding, nil), label: Text(title))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey, selection: Binding<[PhotosPickerItem]>, maxSelectionCount: Int? = nil,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic
    ) {
        self.init(
            request: .many(selection, maxSelectionCount, selectionBehavior, filter, preferredItemEncoding, nil),
            label: Text(titleKey))
    }

    @_disfavoredOverload nonisolated public init<S: StringProtocol>(
        _ title: S, selection: Binding<[PhotosPickerItem]>, maxSelectionCount: Int? = nil,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic
    ) {
        self.init(
            request: .many(selection, maxSelectionCount, selectionBehavior, filter, preferredItemEncoding, nil),
            label: Text(title))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey, selection: Binding<PhotosPickerItem?>,
        matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        photoLibrary: PHPhotoLibrary
    ) {
        self.init(request: .one(selection, filter, preferredItemEncoding, photoLibrary), label: Text(titleKey))
    }

    @_disfavoredOverload nonisolated public init<S: StringProtocol>(
        _ title: S, selection: Binding<PhotosPickerItem?>, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        photoLibrary: PHPhotoLibrary
    ) {
        self.init(request: .one(selection, filter, preferredItemEncoding, photoLibrary), label: Text(title))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey, selection: Binding<[PhotosPickerItem]>, maxSelectionCount: Int? = nil,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        photoLibrary: PHPhotoLibrary
    ) {
        self.init(
            request: .many(
                selection, maxSelectionCount, selectionBehavior, filter, preferredItemEncoding, photoLibrary),
            label: Text(titleKey))
    }

    @_disfavoredOverload nonisolated public init<S: StringProtocol>(
        _ title: S, selection: Binding<[PhotosPickerItem]>, maxSelectionCount: Int? = nil,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        photoLibrary: PHPhotoLibrary
    ) {
        self.init(
            request: .many(
                selection, maxSelectionCount, selectionBehavior, filter, preferredItemEncoding, photoLibrary),
            label: Text(title))
    }
}

extension PhotosPicker {
    nonisolated public init<R: RangeExpression>(
        selection: Binding<[PhotosPickerItem]>, selectionRange: R,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        @ViewBuilder label: @Sendable () -> Label
    ) where R.Bound == Int {
        self.init(
            request: .ranged(selection, selectionRange, selectionBehavior, filter, preferredItemEncoding, nil),
            label: label())
    }

    nonisolated public init<R: RangeExpression>(
        selection: Binding<[PhotosPickerItem]>, selectionRange: R,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        photoLibrary: PHPhotoLibrary, @ViewBuilder label: @Sendable () -> Label
    ) where R.Bound == Int {
        self.init(
            request: .ranged(
                selection, selectionRange, selectionBehavior, filter, preferredItemEncoding, photoLibrary),
            label: label())
    }
}

extension PhotosPicker where Label == Text {
    nonisolated public init<R: RangeExpression>(
        _ titleKey: LocalizedStringKey, selection: Binding<[PhotosPickerItem]>, selectionRange: R,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic
    ) where R.Bound == Int {
        self.init(
            request: .ranged(selection, selectionRange, selectionBehavior, filter, preferredItemEncoding, nil),
            label: Text(titleKey))
    }

    @_disfavoredOverload nonisolated public init<S: StringProtocol, R: RangeExpression>(
        _ title: S, selection: Binding<[PhotosPickerItem]>, selectionRange: R,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic
    ) where R.Bound == Int {
        self.init(
            request: .ranged(selection, selectionRange, selectionBehavior, filter, preferredItemEncoding, nil),
            label: Text(title))
    }

    nonisolated public init<R: RangeExpression>(
        _ titleKey: LocalizedStringKey, selection: Binding<[PhotosPickerItem]>, selectionRange: R,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        photoLibrary: PHPhotoLibrary
    ) where R.Bound == Int {
        self.init(
            request: .ranged(
                selection, selectionRange, selectionBehavior, filter, preferredItemEncoding, photoLibrary),
            label: Text(titleKey))
    }

    @_disfavoredOverload nonisolated public init<S: StringProtocol, R: RangeExpression>(
        _ title: S, selection: Binding<[PhotosPickerItem]>, selectionRange: R,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        photoLibrary: PHPhotoLibrary
    ) where R.Bound == Int {
        self.init(
            request: .ranged(
                selection, selectionRange, selectionBehavior, filter, preferredItemEncoding, photoLibrary),
            label: Text(title))
    }
}

/// Opens the picker while a binding asks for it.
private struct PickerOpener: ViewModifier {
    @Binding var isPresented: Bool
    let request: PickerRequest
    @Environment(\.photosPickerSettings) private var settings

    func body(content: Content) -> some View {
        content.background(PickerPresenter(isPresented: $isPresented, request: request, settings: settings))
    }
}

extension View {
    nonisolated public func photosPicker(
        isPresented: Binding<Bool>, selection: Binding<PhotosPickerItem?>, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic
    ) -> some View {
        let request = PickerRequest.one(selection, filter, preferredItemEncoding, nil)
        return modifier(PickerOpener(isPresented: isPresented, request: request))
    }

    nonisolated public func photosPicker(
        isPresented: Binding<Bool>, selection: Binding<[PhotosPickerItem]>, maxSelectionCount: Int? = nil,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic
    ) -> some View {
        let request = PickerRequest.many(
            selection, maxSelectionCount, selectionBehavior, filter, preferredItemEncoding, nil)
        return modifier(PickerOpener(isPresented: isPresented, request: request))
    }

    nonisolated public func photosPicker(
        isPresented: Binding<Bool>, selection: Binding<PhotosPickerItem?>, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        photoLibrary: PHPhotoLibrary
    ) -> some View {
        let request = PickerRequest.one(selection, filter, preferredItemEncoding, photoLibrary)
        return modifier(PickerOpener(isPresented: isPresented, request: request))
    }

    nonisolated public func photosPicker(
        isPresented: Binding<Bool>, selection: Binding<[PhotosPickerItem]>, maxSelectionCount: Int? = nil,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        photoLibrary: PHPhotoLibrary
    ) -> some View {
        let request = PickerRequest.many(
            selection, maxSelectionCount, selectionBehavior, filter, preferredItemEncoding, photoLibrary)
        return modifier(PickerOpener(isPresented: isPresented, request: request))
    }

    nonisolated public func photosPicker<R: RangeExpression>(
        isPresented: Binding<Bool>, selection: Binding<[PhotosPickerItem]>, selectionRange: R,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic
    ) -> some View where R.Bound == Int {
        let request = PickerRequest.ranged(
            selection, selectionRange, selectionBehavior, filter, preferredItemEncoding, nil)
        return modifier(PickerOpener(isPresented: isPresented, request: request))
    }

    nonisolated public func photosPicker<R: RangeExpression>(
        isPresented: Binding<Bool>, selection: Binding<[PhotosPickerItem]>, selectionRange: R,
        selectionBehavior: PhotosPickerSelectionBehavior = .default, matching filter: PHPickerFilter? = nil,
        preferredItemEncoding: PhotosPickerItem.EncodingDisambiguationPolicy = .automatic,
        photoLibrary: PHPhotoLibrary
    ) -> some View where R.Bound == Int {
        let request = PickerRequest.ranged(
            selection, selectionRange, selectionBehavior, filter, preferredItemEncoding, photoLibrary)
        return modifier(PickerOpener(isPresented: isPresented, request: request))
    }
}
