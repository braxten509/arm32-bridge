// What an app expects a person to run next, for the system to suggest.
//
// Used by intents' `predictionConfiguration`. Made by `differences/programs/make_predictions.py`.
// Uses the parameters. This phone makes no suggestions.
//
// Main parts, in order: the protocols and builder, then one declaration per count.

import Foundation

public protocol IntentPredictionConfiguration {
    associatedtype Intent: AppIntent
}

public protocol PredictableIntent: AppIntent {
    associatedtype Prediction: IntentPredictionConfiguration

    @IntentPredictionsBuilder<Self> static var predictionConfiguration: Prediction { get }
}

public struct IntentPrediction<Intent, T>: IntentPredictionConfiguration where Intent: AppIntent {
    /// The app's own way of showing a prediction.
    let show: Any

    public init(displayRepresentation: @escaping () -> DisplayRepresentation) where T == () {
        show = displayRepresentation
    }
}

public struct TupleIntentPrediction<Intent, T>: IntentPredictionConfiguration where Intent: AppIntent {
    let parts: T
}

@resultBuilder
public enum IntentPredictionsBuilder<Intent> where Intent: AppIntent {
    public static func buildExpression<A0: IntentPredictionConfiguration>(_ expression: A0) -> A0
    where Intent == A0.Intent {
        expression
    }

    public static func buildBlock<A0: IntentPredictionConfiguration>(_ block: A0) -> A0 where Intent == A0.Intent {
        block
    }
}

extension IntentPrediction {
    public init<V0, P0>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0
        ) -> DisplayRepresentation
    ) where
        T == KeyPath<Intent, P0>, V0: _IntentValue, V0: Sendable, P0: IntentParameter<V0> {
        show = displayRepresentation
    }

    public init<V0, V1, P0, P1, K0, K1>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1), V0: _IntentValue, V0: Sendable, P0: IntentParameter<V0>, K0: KeyPath<Intent, P0>,
        V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>, K1: KeyPath<Intent, P1> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, P0, P1, P2, K0, K1, K2>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2), V0: _IntentValue, V0: Sendable, P0: IntentParameter<V0>, K0: KeyPath<Intent, P0>,
        V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>, K1: KeyPath<Intent, P1>, V2: _IntentValue,
        V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, V3, P0, P1, P2, P3, K0, K1, K2, K3>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2, _ value3: V3
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2, K3), V0: _IntentValue, V0: Sendable, P0: IntentParameter<V0>, K0: KeyPath<Intent, P0>,
        V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>, K1: KeyPath<Intent, P1>, V2: _IntentValue,
        V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2>, V3: _IntentValue, V3: Sendable,
        P3: IntentParameter<V3>, K3: KeyPath<Intent, P3> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, V3, V4, P0, P1, P2, P3, P4, K0, K1, K2, K3, K4>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2, _ value3: V3, _ value4: V4
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2, K3, K4), V0: _IntentValue, V0: Sendable, P0: IntentParameter<V0>, K0: KeyPath<Intent, P0>,
        V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>, K1: KeyPath<Intent, P1>, V2: _IntentValue,
        V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2>, V3: _IntentValue, V3: Sendable,
        P3: IntentParameter<V3>, K3: KeyPath<Intent, P3>, V4: _IntentValue, V4: Sendable, P4: IntentParameter<V4>,
        K4: KeyPath<Intent, P4> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, V3, V4, V5, P0, P1, P2, P3, P4, P5, K0, K1, K2, K3, K4, K5>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2, _ value3: V3, _ value4: V4,
            _ value5: V5
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2, K3, K4, K5), V0: _IntentValue, V0: Sendable, P0: IntentParameter<V0>,
        K0: KeyPath<Intent, P0>, V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>, K1: KeyPath<Intent, P1>,
        V2: _IntentValue, V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2>, V3: _IntentValue,
        V3: Sendable, P3: IntentParameter<V3>, K3: KeyPath<Intent, P3>, V4: _IntentValue, V4: Sendable,
        P4: IntentParameter<V4>, K4: KeyPath<Intent, P4>, V5: _IntentValue, V5: Sendable, P5: IntentParameter<V5>,
        K5: KeyPath<Intent, P5> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, V3, V4, V5, V6, P0, P1, P2, P3, P4, P5, P6, K0, K1, K2, K3, K4, K5, K6>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2, _ value3: V3, _ value4: V4,
            _ value5: V5, _ value6: V6
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2, K3, K4, K5, K6), V0: _IntentValue, V0: Sendable, P0: IntentParameter<V0>,
        K0: KeyPath<Intent, P0>, V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>, K1: KeyPath<Intent, P1>,
        V2: _IntentValue, V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2>, V3: _IntentValue,
        V3: Sendable, P3: IntentParameter<V3>, K3: KeyPath<Intent, P3>, V4: _IntentValue, V4: Sendable,
        P4: IntentParameter<V4>, K4: KeyPath<Intent, P4>, V5: _IntentValue, V5: Sendable, P5: IntentParameter<V5>,
        K5: KeyPath<Intent, P5>, V6: _IntentValue, V6: Sendable, P6: IntentParameter<V6>, K6: KeyPath<Intent, P6> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, V3, V4, V5, V6, V7, P0, P1, P2, P3, P4, P5, P6, P7, K0, K1, K2, K3, K4, K5, K6, K7>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2, _ value3: V3, _ value4: V4,
            _ value5: V5, _ value6: V6, _ value7: V7
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2, K3, K4, K5, K6, K7), V0: _IntentValue, V0: Sendable, P0: IntentParameter<V0>,
        K0: KeyPath<Intent, P0>, V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>, K1: KeyPath<Intent, P1>,
        V2: _IntentValue, V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2>, V3: _IntentValue,
        V3: Sendable, P3: IntentParameter<V3>, K3: KeyPath<Intent, P3>, V4: _IntentValue, V4: Sendable,
        P4: IntentParameter<V4>, K4: KeyPath<Intent, P4>, V5: _IntentValue, V5: Sendable, P5: IntentParameter<V5>,
        K5: KeyPath<Intent, P5>, V6: _IntentValue, V6: Sendable, P6: IntentParameter<V6>, K6: KeyPath<Intent, P6>,
        V7: _IntentValue, V7: Sendable, P7: IntentParameter<V7>, K7: KeyPath<Intent, P7> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, V3, V4, V5, V6, V7, V8, P0, P1, P2, P3, P4, P5, P6, P7, P8, K0, K1, K2, K3, K4, K5, K6,
        K7, K8>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2, _ value3: V3, _ value4: V4,
            _ value5: V5, _ value6: V6, _ value7: V7, _ value8: V8
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2, K3, K4, K5, K6, K7, K8), V0: _IntentValue, V0: Sendable, P0: IntentParameter<V0>,
        K0: KeyPath<Intent, P0>, V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>, K1: KeyPath<Intent, P1>,
        V2: _IntentValue, V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2>, V3: _IntentValue,
        V3: Sendable, P3: IntentParameter<V3>, K3: KeyPath<Intent, P3>, V4: _IntentValue, V4: Sendable,
        P4: IntentParameter<V4>, K4: KeyPath<Intent, P4>, V5: _IntentValue, V5: Sendable, P5: IntentParameter<V5>,
        K5: KeyPath<Intent, P5>, V6: _IntentValue, V6: Sendable, P6: IntentParameter<V6>, K6: KeyPath<Intent, P6>,
        V7: _IntentValue, V7: Sendable, P7: IntentParameter<V7>, K7: KeyPath<Intent, P7>, V8: _IntentValue,
        V8: Sendable, P8: IntentParameter<V8>, K8: KeyPath<Intent, P8> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, V3, V4, V5, V6, V7, V8, V9, P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, K0, K1, K2, K3, K4,
        K5, K6, K7, K8, K9>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2, _ value3: V3, _ value4: V4,
            _ value5: V5, _ value6: V6, _ value7: V7, _ value8: V8, _ value9: V9
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2, K3, K4, K5, K6, K7, K8, K9), V0: _IntentValue, V0: Sendable, P0: IntentParameter<V0>,
        K0: KeyPath<Intent, P0>, V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>, K1: KeyPath<Intent, P1>,
        V2: _IntentValue, V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2>, V3: _IntentValue,
        V3: Sendable, P3: IntentParameter<V3>, K3: KeyPath<Intent, P3>, V4: _IntentValue, V4: Sendable,
        P4: IntentParameter<V4>, K4: KeyPath<Intent, P4>, V5: _IntentValue, V5: Sendable, P5: IntentParameter<V5>,
        K5: KeyPath<Intent, P5>, V6: _IntentValue, V6: Sendable, P6: IntentParameter<V6>, K6: KeyPath<Intent, P6>,
        V7: _IntentValue, V7: Sendable, P7: IntentParameter<V7>, K7: KeyPath<Intent, P7>, V8: _IntentValue,
        V8: Sendable, P8: IntentParameter<V8>, K8: KeyPath<Intent, P8>, V9: _IntentValue, V9: Sendable,
        P9: IntentParameter<V9>, K9: KeyPath<Intent, P9> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, K0, K1,
        K2, K3, K4, K5, K6, K7, K8, K9, K10>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2, _ value3: V3, _ value4: V4,
            _ value5: V5, _ value6: V6, _ value7: V7, _ value8: V8, _ value9: V9, _ value10: V10
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2, K3, K4, K5, K6, K7, K8, K9, K10), V0: _IntentValue, V0: Sendable, P0: IntentParameter<V0>,
        K0: KeyPath<Intent, P0>, V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>, K1: KeyPath<Intent, P1>,
        V2: _IntentValue, V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2>, V3: _IntentValue,
        V3: Sendable, P3: IntentParameter<V3>, K3: KeyPath<Intent, P3>, V4: _IntentValue, V4: Sendable,
        P4: IntentParameter<V4>, K4: KeyPath<Intent, P4>, V5: _IntentValue, V5: Sendable, P5: IntentParameter<V5>,
        K5: KeyPath<Intent, P5>, V6: _IntentValue, V6: Sendable, P6: IntentParameter<V6>, K6: KeyPath<Intent, P6>,
        V7: _IntentValue, V7: Sendable, P7: IntentParameter<V7>, K7: KeyPath<Intent, P7>, V8: _IntentValue,
        V8: Sendable, P8: IntentParameter<V8>, K8: KeyPath<Intent, P8>, V9: _IntentValue, V9: Sendable,
        P9: IntentParameter<V9>, K9: KeyPath<Intent, P9>, V10: _IntentValue, V10: Sendable,
        P10: IntentParameter<V10>, K10: KeyPath<Intent, P10> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, V11, P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, P11,
        K0, K1, K2, K3, K4, K5, K6, K7, K8, K9, K10, K11>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2, _ value3: V3, _ value4: V4,
            _ value5: V5, _ value6: V6, _ value7: V7, _ value8: V8, _ value9: V9, _ value10: V10, _ value11: V11
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2, K3, K4, K5, K6, K7, K8, K9, K10, K11), V0: _IntentValue, V0: Sendable,
        P0: IntentParameter<V0>, K0: KeyPath<Intent, P0>, V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>,
        K1: KeyPath<Intent, P1>, V2: _IntentValue, V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2>,
        V3: _IntentValue, V3: Sendable, P3: IntentParameter<V3>, K3: KeyPath<Intent, P3>, V4: _IntentValue,
        V4: Sendable, P4: IntentParameter<V4>, K4: KeyPath<Intent, P4>, V5: _IntentValue, V5: Sendable,
        P5: IntentParameter<V5>, K5: KeyPath<Intent, P5>, V6: _IntentValue, V6: Sendable, P6: IntentParameter<V6>,
        K6: KeyPath<Intent, P6>, V7: _IntentValue, V7: Sendable, P7: IntentParameter<V7>, K7: KeyPath<Intent, P7>,
        V8: _IntentValue, V8: Sendable, P8: IntentParameter<V8>, K8: KeyPath<Intent, P8>, V9: _IntentValue,
        V9: Sendable, P9: IntentParameter<V9>, K9: KeyPath<Intent, P9>, V10: _IntentValue, V10: Sendable,
        P10: IntentParameter<V10>, K10: KeyPath<Intent, P10>, V11: _IntentValue, V11: Sendable,
        P11: IntentParameter<V11>, K11: KeyPath<Intent, P11> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, V11, V12, P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10,
        P11, P12, K0, K1, K2, K3, K4, K5, K6, K7, K8, K9, K10, K11, K12>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2, _ value3: V3, _ value4: V4,
            _ value5: V5, _ value6: V6, _ value7: V7, _ value8: V8, _ value9: V9, _ value10: V10, _ value11: V11,
            _ value12: V12
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2, K3, K4, K5, K6, K7, K8, K9, K10, K11, K12), V0: _IntentValue, V0: Sendable,
        P0: IntentParameter<V0>, K0: KeyPath<Intent, P0>, V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>,
        K1: KeyPath<Intent, P1>, V2: _IntentValue, V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2>,
        V3: _IntentValue, V3: Sendable, P3: IntentParameter<V3>, K3: KeyPath<Intent, P3>, V4: _IntentValue,
        V4: Sendable, P4: IntentParameter<V4>, K4: KeyPath<Intent, P4>, V5: _IntentValue, V5: Sendable,
        P5: IntentParameter<V5>, K5: KeyPath<Intent, P5>, V6: _IntentValue, V6: Sendable, P6: IntentParameter<V6>,
        K6: KeyPath<Intent, P6>, V7: _IntentValue, V7: Sendable, P7: IntentParameter<V7>, K7: KeyPath<Intent, P7>,
        V8: _IntentValue, V8: Sendable, P8: IntentParameter<V8>, K8: KeyPath<Intent, P8>, V9: _IntentValue,
        V9: Sendable, P9: IntentParameter<V9>, K9: KeyPath<Intent, P9>, V10: _IntentValue, V10: Sendable,
        P10: IntentParameter<V10>, K10: KeyPath<Intent, P10>, V11: _IntentValue, V11: Sendable,
        P11: IntentParameter<V11>, K11: KeyPath<Intent, P11>, V12: _IntentValue, V12: Sendable,
        P12: IntentParameter<V12>, K12: KeyPath<Intent, P12> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, V11, V12, V13, P0, P1, P2, P3, P4, P5, P6, P7, P8, P9,
        P10, P11, P12, P13, K0, K1, K2, K3, K4, K5, K6, K7, K8, K9, K10, K11, K12, K13>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2, _ value3: V3, _ value4: V4,
            _ value5: V5, _ value6: V6, _ value7: V7, _ value8: V8, _ value9: V9, _ value10: V10, _ value11: V11,
            _ value12: V12, _ value13: V13
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2, K3, K4, K5, K6, K7, K8, K9, K10, K11, K12, K13), V0: _IntentValue, V0: Sendable,
        P0: IntentParameter<V0>, K0: KeyPath<Intent, P0>, V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>,
        K1: KeyPath<Intent, P1>, V2: _IntentValue, V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2>,
        V3: _IntentValue, V3: Sendable, P3: IntentParameter<V3>, K3: KeyPath<Intent, P3>, V4: _IntentValue,
        V4: Sendable, P4: IntentParameter<V4>, K4: KeyPath<Intent, P4>, V5: _IntentValue, V5: Sendable,
        P5: IntentParameter<V5>, K5: KeyPath<Intent, P5>, V6: _IntentValue, V6: Sendable, P6: IntentParameter<V6>,
        K6: KeyPath<Intent, P6>, V7: _IntentValue, V7: Sendable, P7: IntentParameter<V7>, K7: KeyPath<Intent, P7>,
        V8: _IntentValue, V8: Sendable, P8: IntentParameter<V8>, K8: KeyPath<Intent, P8>, V9: _IntentValue,
        V9: Sendable, P9: IntentParameter<V9>, K9: KeyPath<Intent, P9>, V10: _IntentValue, V10: Sendable,
        P10: IntentParameter<V10>, K10: KeyPath<Intent, P10>, V11: _IntentValue, V11: Sendable,
        P11: IntentParameter<V11>, K11: KeyPath<Intent, P11>, V12: _IntentValue, V12: Sendable,
        P12: IntentParameter<V12>, K12: KeyPath<Intent, P12>, V13: _IntentValue, V13: Sendable,
        P13: IntentParameter<V13>, K13: KeyPath<Intent, P13> {
        show = displayRepresentation
    }

    public init<V0, V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, V11, V12, V13, V14, P0, P1, P2, P3, P4, P5, P6, P7, P8,
        P9, P10, P11, P12, P13, P14, K0, K1, K2, K3, K4, K5, K6, K7, K8, K9, K10, K11, K12, K13, K14>(
        parameters: T,
        displayRepresentation: @escaping (_ value0: V0, _ value1: V1, _ value2: V2, _ value3: V3, _ value4: V4,
            _ value5: V5, _ value6: V6, _ value7: V7, _ value8: V8, _ value9: V9, _ value10: V10, _ value11: V11,
            _ value12: V12, _ value13: V13, _ value14: V14
        ) -> DisplayRepresentation
    ) where
        T == (K0, K1, K2, K3, K4, K5, K6, K7, K8, K9, K10, K11, K12, K13, K14), V0: _IntentValue, V0: Sendable,
        P0: IntentParameter<V0>, K0: KeyPath<Intent, P0>, V1: _IntentValue, V1: Sendable, P1: IntentParameter<V1>,
        K1: KeyPath<Intent, P1>, V2: _IntentValue, V2: Sendable, P2: IntentParameter<V2>, K2: KeyPath<Intent, P2>,
        V3: _IntentValue, V3: Sendable, P3: IntentParameter<V3>, K3: KeyPath<Intent, P3>, V4: _IntentValue,
        V4: Sendable, P4: IntentParameter<V4>, K4: KeyPath<Intent, P4>, V5: _IntentValue, V5: Sendable,
        P5: IntentParameter<V5>, K5: KeyPath<Intent, P5>, V6: _IntentValue, V6: Sendable, P6: IntentParameter<V6>,
        K6: KeyPath<Intent, P6>, V7: _IntentValue, V7: Sendable, P7: IntentParameter<V7>, K7: KeyPath<Intent, P7>,
        V8: _IntentValue, V8: Sendable, P8: IntentParameter<V8>, K8: KeyPath<Intent, P8>, V9: _IntentValue,
        V9: Sendable, P9: IntentParameter<V9>, K9: KeyPath<Intent, P9>, V10: _IntentValue, V10: Sendable,
        P10: IntentParameter<V10>, K10: KeyPath<Intent, P10>, V11: _IntentValue, V11: Sendable,
        P11: IntentParameter<V11>, K11: KeyPath<Intent, P11>, V12: _IntentValue, V12: Sendable,
        P12: IntentParameter<V12>, K12: KeyPath<Intent, P12>, V13: _IntentValue, V13: Sendable,
        P13: IntentParameter<V13>, K13: KeyPath<Intent, P13>, V14: _IntentValue, V14: Sendable,
        P14: IntentParameter<V14>, K14: KeyPath<Intent, P14> {
        show = displayRepresentation
    }
}
