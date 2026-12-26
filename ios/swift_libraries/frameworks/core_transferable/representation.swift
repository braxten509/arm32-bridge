// The promise a type makes about how its values travel, and the builder that lists the ways.
//
// Used by every other file here, by our SwiftUI, and by games.
// Uses `TupleTransferRepresentation` for lists of ways.
//
// Main parts, in order: the two protocols, `Never`, and the builder.

import Combine
import Foundation
import UniformTypeIdentifiers

@preconcurrency public protocol Transferable: Sendable {
    associatedtype Representation: TransferRepresentation
    @TransferRepresentationBuilder<Self> static var transferRepresentation: Representation { get }
}

public protocol TransferRepresentation<Item>: Sendable {
    associatedtype Item: Transferable
    associatedtype Body: TransferRepresentation
    @TransferRepresentationBuilder<Item> var body: Body { get }
}

@_originallyDefinedIn(module: "SwiftUI", iOS 18.0)
@available(iOS 13.0, *)
extension Never {
    public typealias Body = Never
    public var body: Never { return fatalError("nothing is ever here") }
}

extension Never: TransferRepresentation {
    public typealias Item = Never
}

extension Never: Transferable {
    public typealias Representation = Never
    public static var transferRepresentation: Never { return fatalError("nothing is ever here") }
}

extension TransferRepresentation where Body == Never {
    public var body: Never { return fatalError("\(Self.self) has no parts") }
}

@resultBuilder
public struct TransferRepresentationBuilder<Item: Transferable> {
    public static func buildExpression<Encoder, Decoder>(
        _ content: CodableRepresentation<Item, Encoder, Decoder>
    ) -> CodableRepresentation<Item, Encoder, Decoder>
    where
        Item: Decodable, Item: Encodable, Encoder: TopLevelEncoder, Decoder: TopLevelDecoder,
        Encoder.Output == Data, Decoder.Input == Data
    {
        return content
    }

    @_alwaysEmitIntoClient
    public static func buildExpression<R>(_ content: R) -> R where Item == R.Item, R: TransferRepresentation {
        return content
    }

    @_alwaysEmitIntoClient
    public static func buildBlock<Content>(_ content: Content) -> Content
    where Item == Content.Item, Content: TransferRepresentation {
        return content
    }

    @_alwaysEmitIntoClient
    public static func buildBlock<C1, C2>(
        _ content1: C1, _ content2: C2
    ) -> TupleTransferRepresentation<Item, (C1, C2)>
    where
        Item == C1.Item, C1: TransferRepresentation, C2: TransferRepresentation, C1.Item == C2.Item
    {
        return TupleTransferRepresentation<Item, (C1, C2)>((
            content1, content2
        ))
    }

    @_alwaysEmitIntoClient
    public static func buildBlock<C1, C2, C3>(
        _ content1: C1, _ content2: C2, _ content3: C3
    ) -> TupleTransferRepresentation<Item, (C1, C2, C3)>
    where
        Item == C1.Item, C1: TransferRepresentation, C2: TransferRepresentation, C1.Item == C2.Item,
        C3: TransferRepresentation, C2.Item == C3.Item
    {
        return TupleTransferRepresentation<Item, (C1, C2, C3)>((
            content1, content2, content3
        ))
    }

    @_alwaysEmitIntoClient
    public static func buildBlock<C1, C2, C3, C4>(
        _ content1: C1, _ content2: C2, _ content3: C3, _ content4: C4
    ) -> TupleTransferRepresentation<Item, (C1, C2, C3, C4)>
    where
        Item == C1.Item, C1: TransferRepresentation, C2: TransferRepresentation, C1.Item == C2.Item,
        C3: TransferRepresentation, C2.Item == C3.Item, C4: TransferRepresentation, C3.Item == C4.Item
    {
        return TupleTransferRepresentation<Item, (C1, C2, C3, C4)>((
            content1, content2, content3, content4
        ))
    }

    @_alwaysEmitIntoClient
    public static func buildBlock<C1, C2, C3, C4, C5>(
        _ content1: C1, _ content2: C2, _ content3: C3, _ content4: C4, _ content5: C5
    ) -> TupleTransferRepresentation<Item, (C1, C2, C3, C4, C5)>
    where
        Item == C1.Item, C1: TransferRepresentation, C2: TransferRepresentation, C1.Item == C2.Item,
        C3: TransferRepresentation, C2.Item == C3.Item, C4: TransferRepresentation, C3.Item == C4.Item,
        C5: TransferRepresentation, C4.Item == C5.Item
    {
        return TupleTransferRepresentation<Item, (C1, C2, C3, C4, C5)>((
            content1, content2, content3, content4, content5
        ))
    }

    @_alwaysEmitIntoClient
    public static func buildBlock<C1, C2, C3, C4, C5, C6>(
        _ content1: C1, _ content2: C2, _ content3: C3, _ content4: C4, _ content5: C5, _ content6: C6
    ) -> TupleTransferRepresentation<Item, (C1, C2, C3, C4, C5, C6)>
    where
        Item == C1.Item, C1: TransferRepresentation, C2: TransferRepresentation, C1.Item == C2.Item,
        C3: TransferRepresentation, C2.Item == C3.Item, C4: TransferRepresentation, C3.Item == C4.Item,
        C5: TransferRepresentation, C4.Item == C5.Item, C6: TransferRepresentation, C5.Item == C6.Item
    {
        return TupleTransferRepresentation<Item, (C1, C2, C3, C4, C5, C6)>((
            content1, content2, content3, content4, content5, content6
        ))
    }

    @_alwaysEmitIntoClient
    public static func buildBlock<C1, C2, C3, C4, C5, C6, C7>(
        _ content1: C1, _ content2: C2, _ content3: C3, _ content4: C4, _ content5: C5, _ content6: C6,
        _ content7: C7
    ) -> TupleTransferRepresentation<Item, (C1, C2, C3, C4, C5, C6, C7)>
    where
        Item == C1.Item, C1: TransferRepresentation, C2: TransferRepresentation, C1.Item == C2.Item,
        C3: TransferRepresentation, C2.Item == C3.Item, C4: TransferRepresentation, C3.Item == C4.Item,
        C5: TransferRepresentation, C4.Item == C5.Item, C6: TransferRepresentation, C5.Item == C6.Item,
        C7: TransferRepresentation, C6.Item == C7.Item
    {
        return TupleTransferRepresentation<Item, (C1, C2, C3, C4, C5, C6, C7)>((
            content1, content2, content3, content4, content5, content6, content7
        ))
    }

    @_alwaysEmitIntoClient
    public static func buildBlock<C1, C2, C3, C4, C5, C6, C7, C8>(
        _ content1: C1, _ content2: C2, _ content3: C3, _ content4: C4, _ content5: C5, _ content6: C6,
        _ content7: C7, _ content8: C8
    ) -> TupleTransferRepresentation<Item, (C1, C2, C3, C4, C5, C6, C7, C8)>
    where
        Item == C1.Item, C1: TransferRepresentation, C2: TransferRepresentation, C1.Item == C2.Item,
        C3: TransferRepresentation, C2.Item == C3.Item, C4: TransferRepresentation, C3.Item == C4.Item,
        C5: TransferRepresentation, C4.Item == C5.Item, C6: TransferRepresentation, C5.Item == C6.Item,
        C7: TransferRepresentation, C6.Item == C7.Item, C8: TransferRepresentation, C7.Item == C8.Item
    {
        return TupleTransferRepresentation<Item, (C1, C2, C3, C4, C5, C6, C7, C8)>((
            content1, content2, content3, content4, content5, content6, content7, content8
        ))
    }

    @_alwaysEmitIntoClient
    public static func buildBlock<C1, C2, C3, C4, C5, C6, C7, C8, C9>(
        _ content1: C1, _ content2: C2, _ content3: C3, _ content4: C4, _ content5: C5, _ content6: C6,
        _ content7: C7, _ content8: C8, _ content9: C9
    ) -> TupleTransferRepresentation<Item, (C1, C2, C3, C4, C5, C6, C7, C8, C9)>
    where
        Item == C1.Item, C1: TransferRepresentation, C2: TransferRepresentation, C1.Item == C2.Item,
        C3: TransferRepresentation, C2.Item == C3.Item, C4: TransferRepresentation, C3.Item == C4.Item,
        C5: TransferRepresentation, C4.Item == C5.Item, C6: TransferRepresentation, C5.Item == C6.Item,
        C7: TransferRepresentation, C6.Item == C7.Item, C8: TransferRepresentation, C7.Item == C8.Item,
        C9: TransferRepresentation, C8.Item == C9.Item
    {
        return TupleTransferRepresentation<Item, (C1, C2, C3, C4, C5, C6, C7, C8, C9)>((
            content1, content2, content3, content4, content5, content6, content7, content8, content9
        ))
    }

    @_alwaysEmitIntoClient
    public static func buildBlock<C1, C2, C3, C4, C5, C6, C7, C8, C9, C10>(
        _ content1: C1, _ content2: C2, _ content3: C3, _ content4: C4, _ content5: C5, _ content6: C6,
        _ content7: C7, _ content8: C8, _ content9: C9, _ content10: C10
    ) -> TupleTransferRepresentation<Item, (C1, C2, C3, C4, C5, C6, C7, C8, C9, C10)>
    where
        Item == C1.Item, C1: TransferRepresentation, C2: TransferRepresentation, C1.Item == C2.Item,
        C3: TransferRepresentation, C2.Item == C3.Item, C4: TransferRepresentation, C3.Item == C4.Item,
        C5: TransferRepresentation, C4.Item == C5.Item, C6: TransferRepresentation, C5.Item == C6.Item,
        C7: TransferRepresentation, C6.Item == C7.Item, C8: TransferRepresentation, C7.Item == C8.Item,
        C9: TransferRepresentation, C8.Item == C9.Item, C10: TransferRepresentation, C9.Item == C10.Item
    {
        return TupleTransferRepresentation<Item, (C1, C2, C3, C4, C5, C6, C7, C8, C9, C10)>((
            content1, content2, content3, content4, content5, content6, content7, content8, content9, content10
        ))
    }
}
