// The drawing calls Swift's own drawing layer makes by names that Xcode's kit no longer gives.
//
// Used by `build_layers.sh` for the CoreGraphics layer; `layers.patch` calls these instead.
// Uses only Apple's public headers. Main parts, in order: comparing, reading a saved
// dictionary, and dividing.

#include <CoreGraphics/CoreGraphics.h>

static inline bool drawing_transforms_equal(CGAffineTransform first, CGAffineTransform second) {
    return CGAffineTransformEqualToTransform(first, second);
}

static inline bool drawing_rects_equal(CGRect first, CGRect second) { return CGRectEqualToRect(first, second); }

static inline bool drawing_point_from(CFDictionaryRef _Nonnull saved, CGPoint *_Nonnull point) {
    return CGPointMakeWithDictionaryRepresentation(saved, point);
}

static inline bool drawing_size_from(CFDictionaryRef _Nonnull saved, CGSize *_Nonnull size) {
    return CGSizeMakeWithDictionaryRepresentation(saved, size);
}

static inline bool drawing_rect_from(CFDictionaryRef _Nonnull saved, CGRect *_Nonnull rect) {
    return CGRectMakeWithDictionaryRepresentation(saved, rect);
}

static inline void drawing_divide(CGRect rect, CGRect *_Nonnull slice, CGRect *_Nonnull rest, CGFloat amount,
                                  CGRectEdge edge) {
    CGRectDivide(rect, slice, rest, amount, edge);
}
