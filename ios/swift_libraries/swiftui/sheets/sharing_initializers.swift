// Creates share buttons and previews from app-supplied content.
//
// Used by ShareLink and SharePreview calls.
// Uses shared storage for items, labels, and previews.
//
// Main parts, in order: link and preview initializers.

#if canImport(CoreTransferable)
    import CoreTransferable
    import Foundation

    extension ShareLink where PreviewImage == Never, PreviewIcon == Never, Label == DefaultShareLinkLabel {
        nonisolated public init(
            _ title: Text,
            item: String,
            subject: Text? = nil,
            message: Text? = nil
        )
            where Data == CollectionOfOne<String>
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: title))
        }

        nonisolated public init(
            _ title: Text,
            item: URL,
            subject: Text? = nil,
            message: Text? = nil
        )
            where Data == CollectionOfOne<URL>
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: title))
        }

        nonisolated public init(
            _ titleKey: LocalizedStringKey,
            item: String,
            subject: Text? = nil,
            message: Text? = nil
        )
            where Data == CollectionOfOne<String>
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: Text(titleKey)))
        }

        nonisolated public init(
            _ titleKey: LocalizedStringKey,
            item: URL,
            subject: Text? = nil,
            message: Text? = nil
        )
            where Data == CollectionOfOne<URL>
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: Text(titleKey)))
        }

        nonisolated public init<S>(
            _ title: S,
            item: String,
            subject: Text? = nil,
            message: Text? = nil
        )
            where Data == CollectionOfOne<String>, S : StringProtocol
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: Text(verbatim: String(title))))
        }

        nonisolated public init<S>(
            _ title: S,
            item: URL,
            subject: Text? = nil,
            message: Text? = nil
        )
            where Data == CollectionOfOne<URL>, S : StringProtocol
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: Text(verbatim: String(title))))
        }

        nonisolated public init(
            item: String,
            subject: Text? = nil,
            message: Text? = nil
        )
            where Data == CollectionOfOne<String>
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: nil))
        }

        nonisolated public init(
            item: URL,
            subject: Text? = nil,
            message: Text? = nil
        )
            where Data == CollectionOfOne<URL>
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: nil))
        }
    }

    extension ShareLink where Label == DefaultShareLinkLabel {
        nonisolated public init<I>(
            _ title: Text,
            item: I,
            subject: Text? = nil,
            message: Text? = nil,
            preview: SharePreview<PreviewImage, PreviewIcon>
        )
            where Data == CollectionOfOne<I>, I : Transferable
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: { _ in preview },
                label: DefaultShareLinkLabel(title: title))
        }

        nonisolated public init<I>(
            _ titleKey: LocalizedStringKey,
            item: I,
            subject: Text? = nil,
            message: Text? = nil,
            preview: SharePreview<PreviewImage, PreviewIcon>
        )
            where Data == CollectionOfOne<I>, I : Transferable
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: { _ in preview },
                label: DefaultShareLinkLabel(title: Text(titleKey)))
        }

        nonisolated public init<S, I>(
            _ title: S,
            item: I,
            subject: Text? = nil,
            message: Text? = nil,
            preview: SharePreview<PreviewImage, PreviewIcon>
        )
            where Data == CollectionOfOne<I>, S : StringProtocol, I : Transferable
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: { _ in preview },
                label: DefaultShareLinkLabel(title: Text(verbatim: String(title))))
        }

        nonisolated public init(
            _ title: Text,
            items: Data,
            subject: Text? = nil,
            message: Text? = nil,
            preview: @escaping (Data.Element) -> SharePreview<PreviewImage, PreviewIcon>
        )
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: preview,
                label: DefaultShareLinkLabel(title: title))
        }

        nonisolated public init(
            _ titleKey: LocalizedStringKey,
            items: Data,
            subject: Text? = nil,
            message: Text? = nil,
            preview: @escaping (Data.Element) -> SharePreview<PreviewImage, PreviewIcon>
        )
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: preview,
                label: DefaultShareLinkLabel(title: Text(titleKey)))
        }

        nonisolated public init<S>(
            _ title: S,
            items: Data,
            subject: Text? = nil,
            message: Text? = nil,
            preview: @escaping (Data.Element) -> SharePreview<PreviewImage, PreviewIcon>
        )
            where S : StringProtocol
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: preview,
                label: DefaultShareLinkLabel(title: Text(verbatim: String(title))))
        }

        nonisolated public init<I>(
            item: I,
            subject: Text? = nil,
            message: Text? = nil,
            preview: SharePreview<PreviewImage, PreviewIcon>
        )
            where Data == CollectionOfOne<I>, I : Transferable
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: { _ in preview },
                label: DefaultShareLinkLabel(title: nil))
        }

        nonisolated public init(
            items: Data,
            subject: Text? = nil,
            message: Text? = nil,
            preview: @escaping (Data.Element) -> SharePreview<PreviewImage, PreviewIcon>
        )
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: preview,
                label: DefaultShareLinkLabel(title: nil))
        }
    }

    extension ShareLink where PreviewImage == Never, PreviewIcon == Never, Label == DefaultShareLinkLabel,
    Data.Element == URL {
        nonisolated public init(
            _ title: Text,
            items: Data,
            subject: Text? = nil,
            message: Text? = nil
        )
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: title))
        }

        nonisolated public init(
            _ titleKey: LocalizedStringKey,
            items: Data,
            subject: Text? = nil,
            message: Text? = nil
        )
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: Text(titleKey)))
        }

        nonisolated public init<S>(
            _ title: S,
            items: Data,
            subject: Text? = nil,
            message: Text? = nil
        )
            where S : StringProtocol
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: Text(verbatim: String(title))))
        }

        nonisolated public init(
            items: Data,
            subject: Text? = nil,
            message: Text? = nil
        )
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: nil))
        }
    }

    extension ShareLink where PreviewImage == Never, PreviewIcon == Never, Label == DefaultShareLinkLabel,
    Data.Element == String {
        nonisolated public init(
            _ title: Text,
            items: Data,
            subject: Text? = nil,
            message: Text? = nil
        )
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: title))
        }

        nonisolated public init(
            _ titleKey: LocalizedStringKey,
            items: Data,
            subject: Text? = nil,
            message: Text? = nil
        )
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: Text(titleKey)))
        }

        nonisolated public init<S>(
            _ title: S,
            items: Data,
            subject: Text? = nil,
            message: Text? = nil
        )
            where S : StringProtocol
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: Text(verbatim: String(title))))
        }

        nonisolated public init(
            items: Data,
            subject: Text? = nil,
            message: Text? = nil
        )
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: nil,
                label: DefaultShareLinkLabel(title: nil))
        }
    }

    extension ShareLink where PreviewImage == Never, PreviewIcon == Never {
        nonisolated public init(
            item: String,
            subject: Text? = nil,
            message: Text? = nil,
            @ViewBuilder label: () -> Label
        )
            where Data == CollectionOfOne<String>
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: nil,
                label: label())
        }

        nonisolated public init(
            item: URL,
            subject: Text? = nil,
            message: Text? = nil,
            @ViewBuilder label: () -> Label
        )
            where Data == CollectionOfOne<URL>
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: nil,
                label: label())
        }
    }

    extension ShareLink {
        nonisolated public init<I>(
            item: I,
            subject: Text? = nil,
            message: Text? = nil,
            preview: SharePreview<PreviewImage, PreviewIcon>,
            @ViewBuilder label: () -> Label
        )
            where Data == CollectionOfOne<I>, I : Transferable
        {
            self.init(
                payload: CollectionOfOne(item), subject: subject, message: message,
                previews: { _ in preview },
                label: label())
        }

        nonisolated public init(
            items: Data,
            subject: Text? = nil,
            message: Text? = nil,
            preview: @escaping (Data.Element) -> SharePreview<PreviewImage, PreviewIcon>,
            @ViewBuilder label: () -> Label
        )
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: preview,
                label: label())
        }
    }

    extension ShareLink where PreviewImage == Never, PreviewIcon == Never, Data.Element == URL {
        nonisolated public init(
            items: Data,
            subject: Text? = nil,
            message: Text? = nil,
            @ViewBuilder label: () -> Label
        )
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: nil,
                label: label())
        }
    }

    extension ShareLink where PreviewImage == Never, PreviewIcon == Never, Data.Element == String {
        nonisolated public init(
            items: Data,
            subject: Text? = nil,
            message: Text? = nil,
            @ViewBuilder label: () -> Label
        )
        {
            self.init(
                payload: items, subject: subject, message: message,
                previews: nil,
                label: label())
        }
    }

    extension SharePreview where Image == Never, Icon == Never {
        public init(_ title: Text) {
            self.init(previewTitle: title, image: nil, icon: nil)
        }

        public init(_ titleKey: LocalizedStringKey) {
            self.init(previewTitle: Text(titleKey), image: nil, icon: nil)
        }

        public init<S>(_ title: S) where S : StringProtocol {
            self.init(previewTitle: Text(verbatim: String(title)), image: nil, icon: nil)
        }
    }

    extension SharePreview where Image == Never {
        public init(_ title: Text, icon: Icon) {
            self.init(previewTitle: title, image: nil, icon: icon)
        }

        public init(_ titleKey: LocalizedStringKey, icon: Icon) {
            self.init(previewTitle: Text(titleKey), image: nil, icon: icon)
        }

        public init<S>(_ title: S, icon: Icon) where S : StringProtocol {
            self.init(previewTitle: Text(verbatim: String(title)), image: nil, icon: icon)
        }
    }

    extension SharePreview where Icon == Never {
        public init(_ title: Text, image: Image) {
            self.init(previewTitle: title, image: image, icon: nil)
        }

        public init(_ titleKey: LocalizedStringKey, image: Image) {
            self.init(previewTitle: Text(titleKey), image: image, icon: nil)
        }

        public init<S>(_ title: S, image: Image) where S : StringProtocol {
            self.init(previewTitle: Text(verbatim: String(title)), image: image, icon: nil)
        }
    }

    extension SharePreview {
        public init(_ title: Text, image: Image, icon: Icon) {
            self.init(previewTitle: title, image: image, icon: icon)
        }

        public init(_ titleKey: LocalizedStringKey, image: Image, icon: Icon) {
            self.init(previewTitle: Text(titleKey), image: image, icon: icon)
        }

        public init<S>(_ title: S, image: Image, icon: Icon) where S : StringProtocol {
            self.init(previewTitle: Text(verbatim: String(title)), image: image, icon: icon)
        }
    }
#endif
