// The builder blocks that gather several predictions.
//
// Used by intents' `predictionConfiguration`. Made by `differences/programs/make_predictions.py`.
// Uses the parameters. The predictions are kept as given.
//
// Main parts, in order: one block per count.

import Foundation

extension IntentPredictionsBuilder {
    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent
    {
        TupleIntentPrediction(parts: (a0, a1))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration, A3: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2, _ a3: A3
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2, A3)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent, A2.Intent == A3.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2, a3))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration, A3: IntentPredictionConfiguration, A4: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2, _ a3: A3, _ a4: A4
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2, A3, A4)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent, A2.Intent == A3.Intent,
        A3.Intent == A4.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2, a3, a4))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration, A3: IntentPredictionConfiguration, A4: IntentPredictionConfiguration,
        A5: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2, _ a3: A3, _ a4: A4, _ a5: A5
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2, A3, A4, A5)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent, A2.Intent == A3.Intent,
        A3.Intent == A4.Intent, A4.Intent == A5.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2, a3, a4, a5))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration, A3: IntentPredictionConfiguration, A4: IntentPredictionConfiguration,
        A5: IntentPredictionConfiguration, A6: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2, _ a3: A3, _ a4: A4, _ a5: A5, _ a6: A6
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2, A3, A4, A5, A6)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent, A2.Intent == A3.Intent,
        A3.Intent == A4.Intent, A4.Intent == A5.Intent, A5.Intent == A6.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2, a3, a4, a5, a6))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration, A3: IntentPredictionConfiguration, A4: IntentPredictionConfiguration,
        A5: IntentPredictionConfiguration, A6: IntentPredictionConfiguration, A7: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2, _ a3: A3, _ a4: A4, _ a5: A5, _ a6: A6, _ a7: A7
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2, A3, A4, A5, A6, A7)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent, A2.Intent == A3.Intent,
        A3.Intent == A4.Intent, A4.Intent == A5.Intent, A5.Intent == A6.Intent, A6.Intent == A7.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2, a3, a4, a5, a6, a7))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration, A3: IntentPredictionConfiguration, A4: IntentPredictionConfiguration,
        A5: IntentPredictionConfiguration, A6: IntentPredictionConfiguration, A7: IntentPredictionConfiguration,
        A8: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2, _ a3: A3, _ a4: A4, _ a5: A5, _ a6: A6, _ a7: A7, _ a8: A8
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2, A3, A4, A5, A6, A7, A8)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent, A2.Intent == A3.Intent,
        A3.Intent == A4.Intent, A4.Intent == A5.Intent, A5.Intent == A6.Intent, A6.Intent == A7.Intent,
        A7.Intent == A8.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2, a3, a4, a5, a6, a7, a8))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration, A3: IntentPredictionConfiguration, A4: IntentPredictionConfiguration,
        A5: IntentPredictionConfiguration, A6: IntentPredictionConfiguration, A7: IntentPredictionConfiguration,
        A8: IntentPredictionConfiguration, A9: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2, _ a3: A3, _ a4: A4, _ a5: A5, _ a6: A6, _ a7: A7, _ a8: A8, _ a9: A9
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2, A3, A4, A5, A6, A7, A8, A9)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent, A2.Intent == A3.Intent,
        A3.Intent == A4.Intent, A4.Intent == A5.Intent, A5.Intent == A6.Intent, A6.Intent == A7.Intent,
        A7.Intent == A8.Intent, A8.Intent == A9.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2, a3, a4, a5, a6, a7, a8, a9))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration, A3: IntentPredictionConfiguration, A4: IntentPredictionConfiguration,
        A5: IntentPredictionConfiguration, A6: IntentPredictionConfiguration, A7: IntentPredictionConfiguration,
        A8: IntentPredictionConfiguration, A9: IntentPredictionConfiguration, A10: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2, _ a3: A3, _ a4: A4, _ a5: A5, _ a6: A6, _ a7: A7, _ a8: A8, _ a9: A9,
        _ a10: A10
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2, A3, A4, A5, A6, A7, A8, A9, A10)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent, A2.Intent == A3.Intent,
        A3.Intent == A4.Intent, A4.Intent == A5.Intent, A5.Intent == A6.Intent, A6.Intent == A7.Intent,
        A7.Intent == A8.Intent, A8.Intent == A9.Intent, A9.Intent == A10.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration, A3: IntentPredictionConfiguration, A4: IntentPredictionConfiguration,
        A5: IntentPredictionConfiguration, A6: IntentPredictionConfiguration, A7: IntentPredictionConfiguration,
        A8: IntentPredictionConfiguration, A9: IntentPredictionConfiguration, A10: IntentPredictionConfiguration,
        A11: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2, _ a3: A3, _ a4: A4, _ a5: A5, _ a6: A6, _ a7: A7, _ a8: A8, _ a9: A9,
        _ a10: A10, _ a11: A11
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2, A3, A4, A5, A6, A7, A8, A9, A10, A11)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent, A2.Intent == A3.Intent,
        A3.Intent == A4.Intent, A4.Intent == A5.Intent, A5.Intent == A6.Intent, A6.Intent == A7.Intent,
        A7.Intent == A8.Intent, A8.Intent == A9.Intent, A9.Intent == A10.Intent, A10.Intent == A11.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration, A3: IntentPredictionConfiguration, A4: IntentPredictionConfiguration,
        A5: IntentPredictionConfiguration, A6: IntentPredictionConfiguration, A7: IntentPredictionConfiguration,
        A8: IntentPredictionConfiguration, A9: IntentPredictionConfiguration, A10: IntentPredictionConfiguration,
        A11: IntentPredictionConfiguration, A12: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2, _ a3: A3, _ a4: A4, _ a5: A5, _ a6: A6, _ a7: A7, _ a8: A8, _ a9: A9,
        _ a10: A10, _ a11: A11, _ a12: A12
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2, A3, A4, A5, A6, A7, A8, A9, A10, A11, A12)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent, A2.Intent == A3.Intent,
        A3.Intent == A4.Intent, A4.Intent == A5.Intent, A5.Intent == A6.Intent, A6.Intent == A7.Intent,
        A7.Intent == A8.Intent, A8.Intent == A9.Intent, A9.Intent == A10.Intent, A10.Intent == A11.Intent,
        A11.Intent == A12.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration, A3: IntentPredictionConfiguration, A4: IntentPredictionConfiguration,
        A5: IntentPredictionConfiguration, A6: IntentPredictionConfiguration, A7: IntentPredictionConfiguration,
        A8: IntentPredictionConfiguration, A9: IntentPredictionConfiguration, A10: IntentPredictionConfiguration,
        A11: IntentPredictionConfiguration, A12: IntentPredictionConfiguration, A13: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2, _ a3: A3, _ a4: A4, _ a5: A5, _ a6: A6, _ a7: A7, _ a8: A8, _ a9: A9,
        _ a10: A10, _ a11: A11, _ a12: A12, _ a13: A13
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2, A3, A4, A5, A6, A7, A8, A9, A10, A11, A12, A13)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent, A2.Intent == A3.Intent,
        A3.Intent == A4.Intent, A4.Intent == A5.Intent, A5.Intent == A6.Intent, A6.Intent == A7.Intent,
        A7.Intent == A8.Intent, A8.Intent == A9.Intent, A9.Intent == A10.Intent, A10.Intent == A11.Intent,
        A11.Intent == A12.Intent, A12.Intent == A13.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13))
    }

    public static func buildBlock<A0: IntentPredictionConfiguration, A1: IntentPredictionConfiguration,
        A2: IntentPredictionConfiguration, A3: IntentPredictionConfiguration, A4: IntentPredictionConfiguration,
        A5: IntentPredictionConfiguration, A6: IntentPredictionConfiguration, A7: IntentPredictionConfiguration,
        A8: IntentPredictionConfiguration, A9: IntentPredictionConfiguration, A10: IntentPredictionConfiguration,
        A11: IntentPredictionConfiguration, A12: IntentPredictionConfiguration, A13: IntentPredictionConfiguration,
        A14: IntentPredictionConfiguration>(
        _ a0: A0, _ a1: A1, _ a2: A2, _ a3: A3, _ a4: A4, _ a5: A5, _ a6: A6, _ a7: A7, _ a8: A8, _ a9: A9,
        _ a10: A10, _ a11: A11, _ a12: A12, _ a13: A13, _ a14: A14
    ) -> TupleIntentPrediction<A0.Intent, (A0, A1, A2, A3, A4, A5, A6, A7, A8, A9, A10, A11, A12, A13, A14)>
    where
        Intent == A0.Intent, A0.Intent == A1.Intent, A1.Intent == A2.Intent, A2.Intent == A3.Intent,
        A3.Intent == A4.Intent, A4.Intent == A5.Intent, A5.Intent == A6.Intent, A6.Intent == A7.Intent,
        A7.Intent == A8.Intent, A8.Intent == A9.Intent, A9.Intent == A10.Intent, A10.Intent == A11.Intent,
        A11.Intent == A12.Intent, A12.Intent == A13.Intent, A13.Intent == A14.Intent
    {
        TupleIntentPrediction(parts: (a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13, a14))
    }
}
