#include "simd_distance.h"

#include <math.h>

float sema_cosine_distance_f32(const float *left, const float *right, size_t len) {
    float dot = 0.0f;
    float left_norm = 0.0f;
    float right_norm = 0.0f;

    for (size_t i = 0; i < len; i++) {
        dot += left[i] * right[i];
        left_norm += left[i] * left[i];
        right_norm += right[i] * right[i];
    }

    if (left_norm == 0.0f || right_norm == 0.0f) {
        return 1.0f;
    }

    return 1.0f - dot / (sqrtf(left_norm) * sqrtf(right_norm));
}
