// A page's text, tables and lists.
//
// Used by programs that read documents. Recognizing one needs Apple's models, so ours come from storage.
// Uses the text, barcode and data detector results.
//
// Main parts, in order: the observation, its container, tables, lists, detected data, text.

import CoreGraphics
import CoreMedia
import DataDetection
import Foundation

private func region(around parts: [NormalizedRegion]) -> NormalizedRegion {
    let boxes = parts.filter { $0.pointCount > 0 }.map { $0.boundingBox.cgRect }
    guard let first = boxes.first else { return NormalizedRegion(outline: []) }
    let box = boxes.dropFirst().reduce(first) { $0.union($1) }
    return NormalizedRegion(outline: [
        NormalizedPoint(x: box.minX, y: box.minY), NormalizedPoint(x: box.maxX, y: box.minY),
        NormalizedPoint(x: box.maxX, y: box.maxY), NormalizedPoint(x: box.minX, y: box.maxY),
    ])
}

public struct DocumentObservation: VisionObservation {
    public let document: DocumentObservation.Container
    let origin: ObservationOrigin

    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var description: String { return "DocumentObservation \(document.text.transcript)" }

    public static func == (a: DocumentObservation, b: DocumentObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension DocumentObservation: Codable {}

extension DocumentObservation {
    public struct Container: BoundingRegionProviding, Sendable, Equatable, Hashable, Codable {
        public var title: DocumentObservation.Container.Text?
        public var text: DocumentObservation.Container.Text
        public var paragraphs: [DocumentObservation.Container.Text]
        public var barcodes: [BarcodeObservation]
        public var tables: [DocumentObservation.Container.Table]
        public var lists: [DocumentObservation.Container.List]

        public var boundingRegion: NormalizedRegion {
            return region(around: [text.boundingRegion] + tables.map { $0.boundingRegion }
                + lists.map { $0.boundingRegion })
        }
    }
}

extension DocumentObservation.Container {
    public struct Table: BoundingRegionProviding, Sendable, Equatable, Hashable, Codable {
        public struct Cell: Sendable, Equatable, Hashable, Codable {
            // A cell holds a whole container again, so it is kept one step away.
            private var held: [DocumentObservation.Container]
            public var content: DocumentObservation.Container {
                get { return held[0] }
                set { held = [newValue] }
            }
            public var rowRange: ClosedRange<Int> {
                get { return rows.first...rows.last }
                set { rows = Span(first: newValue.lowerBound, last: newValue.upperBound) }
            }
            public var columnRange: ClosedRange<Int> {
                get { return columns.first...columns.last }
                set { columns = Span(first: newValue.lowerBound, last: newValue.upperBound) }
            }
            private var rows: Span
            private var columns: Span

            private struct Span: Sendable, Equatable, Hashable, Codable {
                var first: Int
                var last: Int
            }
        }

        public var rows: [[DocumentObservation.Container.Table.Cell]]
        public var columns: [[DocumentObservation.Container.Table.Cell]]

        public func cell(row: Int, col: Int) -> DocumentObservation.Container.Table.Cell? {
            return rows.joined().first { $0.rowRange.contains(row) && $0.columnRange.contains(col) }
        }

        public var boundingRegion: NormalizedRegion {
            return region(around: rows.joined().map { $0.content.boundingRegion })
        }
    }

    public struct List: BoundingRegionProviding, Sendable, Equatable, Hashable, Codable {
        public struct Item: Sendable, Equatable, Hashable, Codable {
            private var held: [DocumentObservation.Container]
            public var content: DocumentObservation.Container {
                get { return held[0] }
                set { held = [newValue] }
            }
            public var markerType: DocumentObservation.Container.List.Marker?
            public var markerString: String
            public var itemString: String
        }

        public enum Marker: Sendable, Equatable, Hashable, Codable {
            case bullet
            case hyphen
            case lowercaseLatin
            case uppercaseLatin
            case decimal
            case decorativeDecimal
            case compositeDecimal
        }

        public var items: [DocumentObservation.Container.List.Item]

        public var boundingRegion: NormalizedRegion {
            return region(around: items.map { $0.content.boundingRegion })
        }
    }

    public struct DataDetectorMatch: BoundingRegionProviding, Sendable, Equatable, Hashable, Codable {
        public var match: DataDetector.Match
        private var corners: [NormalizedPoint]

        public var boundingRegion: NormalizedRegion { return NormalizedRegion(outline: corners) }

        public static func == (
            a: DocumentObservation.Container.DataDetectorMatch, b: DocumentObservation.Container.DataDetectorMatch
        ) -> Bool {
            return a.match == b.match && a.corners == b.corners
        }

        public func hash(into hasher: inout Hasher) {
            hasher.combine(corners)
        }

        // A detector's match has no written form, and our Vision makes none.
        public func encode(to encoder: any Encoder) throws {
            throw EncodingError.invalidValue(
                match, EncodingError.Context(codingPath: encoder.codingPath, debugDescription: "a match"))
        }

        public init(from decoder: any Decoder) throws {
            throw DecodingError.dataCorrupted(
                DecodingError.Context(codingPath: decoder.codingPath, debugDescription: "a match"))
        }
    }

    public struct Text: BoundingRegionProviding, Sendable, Equatable, Hashable, Codable {
        public enum Alignment: Sendable, Equatable, Hashable, Codable {
            case center
            case leading
            case trailing
        }

        public var detectedData: [DocumentObservation.Container.DataDetectorMatch]
        public var lines: [RecognizedTextObservation]
        public var words: [RecognizedTextObservation]?
        public var textAlignment: DocumentObservation.Container.Text.Alignment?
        public var transcript: String

        public var boundingRegion: NormalizedRegion {
            return region(around: lines.map { $0.boundingRegion })
        }

        // Where each letter lies is not kept; a part of the text covers the whole of it.
        public func boundingRegion(for range: Range<String.Index>) -> NormalizedRegion? {
            return boundingRegion
        }
    }
}
