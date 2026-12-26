// The system's functions for angles, powers and logarithms, each for one kind of number.
//
// Used by movements, effects and shapes. The Swift versions of today's compiler can't be told apart from
// those of the older libraries this one stands on, so the C ones are asked for by their names.
//
// Main parts, in order: angles, then powers.

@_silgen_name("sin")
func sine(_ angle: Double) -> Double
@_silgen_name("cos")
func cosine(_ angle: Double) -> Double
@_silgen_name("tan")
func tangent(_ angle: Double) -> Double
@_silgen_name("atan2")
func angle(_ y: Double, _ x: Double) -> Double
@_silgen_name("acos")
func arcCosine(_ value: Double) -> Double
@_silgen_name("exp")
func exponential(_ value: Double) -> Double
@_silgen_name("log")
func logarithm(_ value: Double) -> Double
@_silgen_name("pow")
func power(_ base: Double, _ exponent: Double) -> Double
