// The maths functions Swift's CGFloat calls, under names of their own.
//
// Used by `build_layers.sh` for the CoreFoundation layer, which now holds CGFloat and may not
// lean on the Darwin layer; `layers.patch` calls these. Uses the C maths library.
// Main part: one function for each.

#include <math.h>

static inline double maths_cos(double value) { return cos(value); }
static inline double maths_sin(double value) { return sin(value); }
static inline double maths_exp(double value) { return exp(value); }
static inline double maths_exp2(double value) { return exp2(value); }
static inline double maths_log(double value) { return log(value); }
static inline double maths_log10(double value) { return log10(value); }
static inline double maths_log2(double value) { return log2(value); }
static inline double maths_nearbyint(double value) { return nearbyint(value); }
static inline double maths_rint(double value) { return rint(value); }
