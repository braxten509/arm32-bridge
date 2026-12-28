// Asking the shop about products, entitlements and subscriptions while a view shows.
//
// Used by programs that fill their own shop screens, and by the views of this folder.
// Uses StoreKit's own questions: the shop knows no product, and nothing has been bought.
//
// Main parts, in order: the states of an answer, what can be done with them, and the view modifiers.

import Foundation
import StoreKit
import SwiftUI

public enum EntitlementTaskState<Value> {
    case loading
    case failure(any Error)
    case success(Value)
}

extension EntitlementTaskState: Sendable where Value: Sendable {}

extension EntitlementTaskState {
    public var value: Value? {
        if case .success(let value) = self { return value }
        return nil
    }
}

extension EntitlementTaskState where Value == VerificationResult<StoreKit.Transaction>? {
    public var transaction: VerificationResult<StoreKit.Transaction>? {
        if case .success(let found) = self { return found }
        return nil
    }
}

extension EntitlementTaskState {
    public func map<NewValue>(_ transform: (Value) throws -> NewValue) rethrows -> EntitlementTaskState<NewValue> {
        switch self {
        case .loading: return .loading
        case .failure(let error): return .failure(error)
        case .success(let value): return .success(try transform(value))
        }
    }

    public func map<NewValue>(
        _ transform: (Value) async throws -> NewValue
    ) async rethrows -> EntitlementTaskState<NewValue> {
        switch self {
        case .loading: return .loading
        case .failure(let error): return .failure(error)
        case .success(let value): return .success(try await transform(value))
        }
    }

    public func flatMap<NewValue>(
        _ transform: (Value) throws -> EntitlementTaskState<NewValue>
    ) rethrows -> EntitlementTaskState<NewValue> {
        switch self {
        case .loading: return .loading
        case .failure(let error): return .failure(error)
        case .success(let value): return try transform(value)
        }
    }

    public func flatMap<NewValue>(
        _ transform: (Value) async throws -> EntitlementTaskState<NewValue>
    ) async rethrows -> EntitlementTaskState<NewValue> {
        switch self {
        case .loading: return .loading
        case .failure(let error): return .failure(error)
        case .success(let value): return try await transform(value)
        }
    }
}

extension Product {
    public enum TaskState: Sendable {
        case loading
        case unavailable
        case failure(any Error)
        case success(Product)
    }

    public enum CollectionTaskState: Sendable {
        case loading
        case failure(any Error)
        case success([Product], unavailable: [Product.ID])
    }
}

extension Product.TaskState {
    public var product: Product? {
        if case .success(let product) = self { return product }
        return nil
    }
}

extension Product.CollectionTaskState {
    public var products: [Product]? {
        if case .success(let products, _) = self { return products }
        return nil
    }
}

/// What the shop answers about one product.
func askShop(for id: Product.ID) async -> Product.TaskState {
    do {
        guard let product = try await Product.products(for: [id]).first else { return .unavailable }
        return .success(product)
    } catch {
        return .failure(error)
    }
}

/// What the shop answers about several products, in the order they were asked for.
func askShop(forAll ids: [Product.ID]) async -> Product.CollectionTaskState {
    do {
        let found = try await Product.products(for: ids)
        let products = ids.compactMap { id in found.first { $0.id == id } }
        return .success(products, unavailable: ids.filter { id in !found.contains { $0.id == id } })
    } catch {
        return .failure(error)
    }
}

extension View {
    nonisolated public func currentEntitlementTask(
        for productID: String, priority: TaskPriority = .medium,
        action: @escaping (EntitlementTaskState<VerificationResult<StoreKit.Transaction>?>) async -> ()
    ) -> some View {
        nonisolated(unsafe) let action = action
        return task(id: productID, priority: priority) { @MainActor in
            await action(.loading)
            let found = await StoreKit.Transaction.currentEntitlement(for: productID)
            await action(.success(found))
        }
    }

    nonisolated public func subscriptionStatusTask(
        for groupID: String, priority: TaskPriority = .medium,
        action: @escaping (EntitlementTaskState<[Product.SubscriptionInfo.Status]>) async -> ()
    ) -> some View {
        nonisolated(unsafe) let action = action
        return task(id: groupID, priority: priority) { @MainActor in
            await action(.loading)
            do {
                let statuses = try await Product.SubscriptionInfo.status(for: groupID)
                await action(.success(statuses))
            } catch {
                await action(.failure(error))
            }
        }
    }

    nonisolated public func storeProductTask(
        for id: Product.ID, priority: TaskPriority = .medium,
        action: @escaping (Product.TaskState) async -> ()
    ) -> some View {
        nonisolated(unsafe) let action = action
        return task(id: id, priority: priority) { @MainActor in
            await action(.loading)
            await action(await askShop(for: id))
        }
    }

    nonisolated public func storeProductsTask(
        for ids: some Collection<Product.ID> & Sendable & Equatable, priority: TaskPriority = .medium,
        action: @escaping (Product.CollectionTaskState) async -> ()
    ) -> some View {
        nonisolated(unsafe) let action = action
        return task(id: ids, priority: priority) { @MainActor in
            await action(.loading)
            await action(await askShop(forAll: Array(ids)))
        }
    }
}
