// Turning a web page into a PDF or a picture, also for sharing and drag and drop.
//
// Used by games that share a page.
// Uses the web view's export calls and CoreTransferable.
//
// Main parts, in order: what to export, exporting, and the transfer forms.

import CoreTransferable
import Foundation
import UIKit
import UniformTypeIdentifiers

extension WebPage: Transferable {
    public nonisolated struct ExportedContentConfiguration: Sendable {
        public struct Region: Sendable {
            let area: CGRect?

            public static func rect(_ rect: CGRect) -> WebPage.ExportedContentConfiguration.Region {
                Region(area: rect)
            }

            public static var contents: WebPage.ExportedContentConfiguration.Region {
                Region(area: nil)
            }
        }

        enum Form: Sendable {
            case pdf
            case image(width: CGFloat?, afterScreenUpdates: Bool)
        }

        let form: Form
        let region: Region
        let allowsTransparentBackground: Bool

        public static func pdf(
            region: WebPage.ExportedContentConfiguration.Region = .contents, allowTransparentBackground: Bool = false
        ) -> WebPage.ExportedContentConfiguration {
            ExportedContentConfiguration(
                form: .pdf, region: region, allowsTransparentBackground: allowTransparentBackground)
        }

        public static func image(
            region: WebPage.ExportedContentConfiguration.Region = .contents, allowTransparentBackground: Bool = false,
            snapshotWidth: CGFloat? = nil, afterScreenUpdates: Bool = true
        ) -> WebPage.ExportedContentConfiguration {
            ExportedContentConfiguration(
                form: .image(width: snapshotWidth, afterScreenUpdates: afterScreenUpdates), region: region,
                allowsTransparentBackground: allowTransparentBackground)
        }
    }

    public nonisolated static var transferRepresentation: some TransferRepresentation {
        DataRepresentation(exportedContentType: .pdf) { (page: WebPage) in
            try await page.exported(as: .pdf())
        }
        DataRepresentation(exportedContentType: .png) { (page: WebPage) in
            try await page.exported(as: .image())
        }
    }

    public nonisolated func exported(as representation: WebPage.ExportedContentConfiguration) async throws -> Data {
        try await export(representation)
    }

    private func export(_ representation: WebPage.ExportedContentConfiguration) async throws -> Data {
        switch representation.form {
        case .pdf:
            let configuration = WKPDFConfiguration()
            configuration.rect = representation.region.area
            configuration.allowTransparentBackground = representation.allowsTransparentBackground
            return try await webView.pdf(configuration: configuration)
        case .image(let width, let afterScreenUpdates):
            let configuration = WKSnapshotConfiguration()
            if let area = representation.region.area {
                configuration.rect = area
            }
            configuration.snapshotWidth = width.map { NSNumber(value: Double($0)) }
            configuration.afterScreenUpdates = afterScreenUpdates
            let picture = try await webView.takeSnapshot(configuration: configuration)
            guard let data = picture.pngData() else { throw WKError(.unknown) }
            return data
        }
    }
}
